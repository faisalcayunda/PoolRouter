//! SSO login for the admin UI over HTTP against real PostgreSQL and Redis (ADR-0011): the OIDC
//! authorization code flow with PKCE, the login state machine, account linking, and what an
//! operator and an attacker can and cannot do.
//!
//! The identity provider is an in-process mock (`Idp`): discovery, JWKS, a token endpoint that
//! checks PKCE, the redirect URI and the client authentication, and test RSA and P-256 keys made at
//! run time (a committed key would trip the secret scanner). The seam is the admin `Router` driven
//! with `tower::ServiceExt::oneshot`, real cookies and `Origin` headers, like `admin_mfa_pg.rs`.
//! The clock is injected, so cache lifetimes and cooldowns are tested by moving it, never by
//! sleeping. Every test uses its own client address (`X-Real-IP`), so the per-address limiter of
//! the SSO navigations does not couple tests to each other.
//!
//! Run by `make -C backend uji-pg`; `#[ignore]`d because it needs `POOLROUTER_TEST_DATABASE_URL`,
//! `POOLROUTER_TEST_DATABASE_URL_SU` and `POOLROUTER_TEST_REDIS`.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::hmac;
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::rsa::{KeyPair as RsaKeyPair, KeySize, PublicKeyComponents};
use aws_lc_rs::signature::{
    ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair as _, RSA_PKCS1_SHA256,
};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::State;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chrono::{DateTime, Duration, TimeZone, Utc};
use poolrouter_core::admin::mfa::totp;
use poolrouter_core::admin::oidc::{AlgIdToken, AturanKlaim};
use poolrouter_core::admin::origin::AsalUi;
use poolrouter_core::admin::password::{KebijakanPassword, ParameterArgon2, hash_password};
use poolrouter_core::config::{LoginPassword, MetodeAuthKlien, OidcConfig};
use poolrouter_core::kredensial::base64url_encode;
use poolrouter_core::secret::Brankas;
use poolrouter_webserver::admin::oidc::{BatasCache, Layanan};
use poolrouter_webserver::admin::pembatas::PembatasLogin;
use poolrouter_webserver::admin::sesi::{AdminState, COOKIE_SESI, router};
use secrecy::SecretString;
use serde_json::{Map, Value, json};
use sqlx::PgPool;
use tokio::net::TcpListener;
use tower::ServiceExt;
use uuid::Uuid;

const ASAL: &str = "https://ui.example.test";
const COOKIE_OIDC: &str = "__Host-pr_oidc";
const COOKIE_PRA_SESI: &str = "__Host-pr_mfa";
const KUNCI_HMAC: &[u8] = b"kunci-hmac-sintetis-untuk-uji-oidc";
const PASSWORD: &str = "kata-sandi-sintetis-yang-panjang";
const CLIENT_ID: &str = "poolrouter-admin";
const CLIENT_SECRET: &str = "secret-klien-uji-xyz-0123456789";
const MULAI: &str = "/admin/v1/auth/oidc/mulai";
const CALLBACK: &str = "/admin/v1/auth/oidc/callback";
const TAUTKAN: &str = "/admin/v1/auth/me/sso/tautkan";
const LEPAS: &str = "/admin/v1/auth/me/sso/lepas";
const LOGOUT: &str = "/admin/v1/auth/logout";

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 18, 8, 0, 0).unwrap()
}

// ============================================================================ test keys

/// RSA and P-256 keys, made once per test process. `asing` shares a `kid` with `a` but is never
/// published: a token signed with it must fail whatever its header says.
struct Kunci {
    a: RsaKeyPair,
    b: RsaKeyPair,
    asing: RsaKeyPair,
    ec: EcdsaKeyPair,
    /// A P-256 key the client uses for `private_key_jwt`, as PKCS#8.
    klien_ec: Vec<u8>,
}

fn kunci() -> &'static Kunci {
    static KUNCI: OnceLock<Kunci> = OnceLock::new();
    KUNCI.get_or_init(|| {
        let rng = SystemRandom::new();
        let ec_pkcs8 =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        let klien_pkcs8 =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        Kunci {
            a: RsaKeyPair::generate(KeySize::Rsa2048).unwrap(),
            b: RsaKeyPair::generate(KeySize::Rsa2048).unwrap(),
            asing: RsaKeyPair::generate(KeySize::Rsa2048).unwrap(),
            ec: EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, ec_pkcs8.as_ref())
                .unwrap(),
            klien_ec: klien_pkcs8.as_ref().to_vec(),
        }
    })
}

/// A PKCS#8 private key as PEM text. The label is split so a secret scanner does not read this
/// source file as a committed key.
fn pem_pkcs8(der: &[u8]) -> String {
    let b64 = STANDARD.encode(der);
    let baris: Vec<&str> = b64
        .as_bytes()
        .chunks(64)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect();
    format!(
        "-----BEGIN {l}-----\n{}\n-----END {l}-----\n",
        baris.join("\n"),
        l = concat!("PRIVATE", " KEY")
    )
}

fn jwk_rsa(kid: &str, k: &RsaKeyPair) -> Value {
    let c = PublicKeyComponents::<Vec<u8>>::from(k.public_key());
    json!({ "kty": "RSA", "kid": kid, "use": "sig", "alg": "RS256",
            "n": base64url_encode(&c.n), "e": base64url_encode(&c.e) })
}

fn jwk_ec(kid: &str, titik: &[u8]) -> Value {
    json!({ "kty": "EC", "kid": kid, "use": "sig", "alg": "ES256", "crv": "P-256",
            "x": base64url_encode(&titik[1..33]), "y": base64url_encode(&titik[33..65]) })
}

// ============================================================================ mock identity provider

/// Which key signs the ID token, and so which `kid` it carries unless overridden.
#[derive(Clone, Copy)]
enum Penanda {
    A,
    B,
    Asing,
    Ec,
}

#[derive(Clone, Copy, PartialEq)]
enum AlgUji {
    Rs256,
    Es256,
    Hs256,
    Tanpa,
}

#[derive(Clone)]
enum KidUji {
    Bawaan,
    Tanpa,
    Ganti(&'static str),
}

/// How the ID token the mock issues differs from a good one.
#[derive(Clone)]
struct TokenOpsi {
    penanda: Penanda,
    alg: AlgUji,
    kid: KidUji,
    set: Vec<(&'static str, Value)>,
    hapus: Vec<&'static str>,
    tanpa_id_token: bool,
}

impl Default for TokenOpsi {
    fn default() -> Self {
        Self {
            penanda: Penanda::A,
            alg: AlgUji::Rs256,
            kid: KidUji::Bawaan,
            set: Vec::new(),
            hapus: Vec::new(),
            tanpa_id_token: false,
        }
    }
}

impl TokenOpsi {
    fn dengan(mut self, nama: &'static str, nilai: Value) -> Self {
        self.set.push((nama, nilai));
        self
    }
    fn tanpa(mut self, nama: &'static str) -> Self {
        self.hapus.push(nama);
        self
    }
    fn ec() -> Self {
        Self {
            penanda: Penanda::Ec,
            alg: AlgUji::Es256,
            ..Self::default()
        }
    }
}

/// What the mock remembers about one issued authorization code.
struct CatatanKode {
    tantangan: String,
    id_token: String,
}

struct IdpState {
    base: String,
    jwks: Mutex<Vec<Value>>,
    cache_control: Mutex<Option<String>>,
    kode: Mutex<HashMap<String, CatatanKode>>,
    /// Make every endpoint answer 503.
    mati: AtomicBool,
    /// Make only the JWKS endpoint answer 503.
    jwks_mati: AtomicBool,
    /// Make the token endpoint answer this status with an `error_description` body.
    token_status: Mutex<Option<u16>>,
    /// A different `issuer` in the discovery document.
    issuer_dok: Mutex<Option<String>>,
    penemuan_hits: AtomicUsize,
    jwks_hits: AtomicUsize,
    token_hits: AtomicUsize,
    /// How the client authenticated at the token endpoint, per accepted request.
    auth: Mutex<Vec<&'static str>>,
    metode: MetodeAuthKlien,
    /// Public key of the client for `private_key_jwt`: the DER of an RSA key or an EC point.
    klien_publik: Mutex<Option<(AlgUji, Vec<u8>)>>,
}

struct Idp {
    base: String,
    s: Arc<IdpState>,
    tugas: tokio::task::JoinHandle<()>,
}

impl Drop for Idp {
    fn drop(&mut self) {
        self.tugas.abort();
    }
}

fn jws(header: &Value, klaim: &Map<String, Value>, tanda: impl FnOnce(&[u8]) -> Vec<u8>) -> String {
    let h = base64url_encode(header.to_string().as_bytes());
    let p = base64url_encode(Value::Object(klaim.clone()).to_string().as_bytes());
    let pesan = format!("{h}.{p}");
    let sig = tanda(pesan.as_bytes());
    format!("{pesan}.{}", base64url_encode(&sig))
}

fn tanda_rsa(k: &RsaKeyPair, pesan: &[u8]) -> Vec<u8> {
    let mut sig = vec![0u8; k.public_modulus_len()];
    k.sign(&RSA_PKCS1_SHA256, &SystemRandom::new(), pesan, &mut sig)
        .unwrap();
    sig
}

fn tanda_ec(k: &EcdsaKeyPair, pesan: &[u8]) -> Vec<u8> {
    k.sign(&SystemRandom::new(), pesan)
        .unwrap()
        .as_ref()
        .to_vec()
}

async fn jalankan_idp(metode: MetodeAuthKlien) -> Idp {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!(
        "http://127.0.0.1:{}/idp",
        listener.local_addr().unwrap().port()
    );
    let k = kunci();
    let s = Arc::new(IdpState {
        base: base.clone(),
        jwks: Mutex::new(vec![
            jwk_rsa("rsa-a", &k.a),
            jwk_ec("ec-1", k.ec.public_key().as_ref()),
        ]),
        cache_control: Mutex::new(None),
        kode: Mutex::new(HashMap::new()),
        mati: AtomicBool::new(false),
        token_status: Mutex::new(None),
        issuer_dok: Mutex::new(None),
        jwks_mati: AtomicBool::new(false),
        penemuan_hits: AtomicUsize::new(0),
        jwks_hits: AtomicUsize::new(0),
        token_hits: AtomicUsize::new(0),
        auth: Mutex::new(Vec::new()),
        metode,
        klien_publik: Mutex::new(None),
    });
    let app = Router::new()
        .route("/idp/.well-known/openid-configuration", get(idp_penemuan))
        .route("/idp/jwks", get(idp_jwks))
        .route("/idp/token", post(idp_token))
        .with_state(s.clone());
    let tugas = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Idp { base, s, tugas }
}

async fn idp_penemuan(State(s): State<Arc<IdpState>>) -> axum::response::Response {
    s.penemuan_hits.fetch_add(1, Ordering::SeqCst);
    if s.mati.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let issuer = s
        .issuer_dok
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_else(|| s.base.clone());
    axum::Json(json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{}/authorize", s.base),
        "token_endpoint": format!("{}/token", s.base),
        "jwks_uri": format!("{}/jwks", s.base),
    }))
    .into_response()
}

async fn idp_jwks(State(s): State<Arc<IdpState>>) -> axum::response::Response {
    s.jwks_hits.fetch_add(1, Ordering::SeqCst);
    if s.mati.load(Ordering::SeqCst) || s.jwks_mati.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let mut res = axum::Json(json!({ "keys": s.jwks.lock().unwrap().clone() })).into_response();
    if let Some(cc) = s.cache_control.lock().unwrap().clone() {
        res.headers_mut()
            .insert(header::CACHE_CONTROL, cc.parse().unwrap());
    }
    res
}

fn form(badan: &str) -> HashMap<String, String> {
    serde_urlencoded::from_str(badan).unwrap_or_default()
}

fn urlenc(v: &str) -> String {
    serde_urlencoded::to_string([("v", v)])
        .unwrap()
        .trim_start_matches("v=")
        .to_owned()
}

/// The token endpoint: single-use code, PKCE S256, the redirect URI, and the client's own
/// authentication by the configured method. Anything wrong is `invalid_grant` or `invalid_client`
/// with an `error_description` the client must never read or log.
async fn idp_token(
    State(s): State<Arc<IdpState>>,
    headers: HeaderMap,
    badan: String,
) -> axum::response::Response {
    s.token_hits.fetch_add(1, Ordering::SeqCst);
    if s.mati.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let galat = |status: StatusCode, kode: &str| {
        (
            status,
            axum::Json(json!({ "error": kode,
                "error_description": "RAHASIA-DESKRIPSI-IDP-jangan-dicatat" })),
        )
            .into_response()
    };
    if let Some(status) = *s.token_status.lock().unwrap() {
        return galat(StatusCode::from_u16(status).unwrap(), "server_error");
    }
    let f = form(&badan);
    // Client authentication, by the method the client is configured for.
    let ok = match s.metode {
        MetodeAuthKlien::SecretPost => {
            let ok = f.get("client_id").map(String::as_str) == Some(CLIENT_ID)
                && f.get("client_secret").map(String::as_str) == Some(CLIENT_SECRET);
            ok.then_some("post")
        }
        MetodeAuthKlien::SecretBasic => {
            let diharapkan = format!(
                "Basic {}",
                STANDARD.encode(format!("{}:{}", urlenc(CLIENT_ID), urlenc(CLIENT_SECRET)))
            );
            let ok = headers
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                == Some(diharapkan.as_str())
                && !f.contains_key("client_secret");
            ok.then_some("basic")
        }
        MetodeAuthKlien::PrivateKeyJwt => {
            let ok = f.get("client_assertion_type").map(String::as_str)
                == Some("urn:ietf:params:oauth:client-assertion-type:jwt-bearer")
                && !f.contains_key("client_secret")
                && f.get("client_assertion")
                    .is_some_and(|a| assertion_sah(&s, a));
            ok.then_some("assertion")
        }
    };
    let Some(cara) = ok else {
        return galat(StatusCode::UNAUTHORIZED, "invalid_client");
    };
    let catatan = f.get("code").and_then(|c| s.kode.lock().unwrap().remove(c));
    let Some(catatan) = catatan else {
        return galat(StatusCode::BAD_REQUEST, "invalid_grant");
    };
    let verifier = f.get("code_verifier").map_or("", String::as_str);
    let tantangan = base64url_encode(digest(&SHA256, verifier.as_bytes()).as_ref());
    if tantangan != catatan.tantangan
        || f.get("redirect_uri").map(String::as_str)
            != Some(format!("{ASAL}/admin/v1/auth/oidc/callback").as_str())
        || f.get("grant_type").map(String::as_str) != Some("authorization_code")
    {
        return galat(StatusCode::BAD_REQUEST, "invalid_grant");
    }
    s.auth.lock().unwrap().push(cara);
    let mut isi = json!({ "access_token": "AKSES-TOKEN-JANGAN-DICATAT", "token_type": "Bearer" });
    if !catatan.id_token.is_empty() {
        isi["id_token"] = json!(catatan.id_token);
    }
    axum::Json(isi).into_response()
}

/// Verify a `client_assertion` against the client's public key: signature, `iss`, `sub`, `aud`
/// (the token endpoint), a short life and a `jti`.
fn assertion_sah(s: &IdpState, jwt: &str) -> bool {
    let Some((alg, publik)) = s.klien_publik.lock().unwrap().clone() else {
        return false;
    };
    let (kunci, algoritma) = match alg {
        AlgUji::Rs256 => (
            jsonwebtoken::DecodingKey::from_rsa_der(&publik),
            jsonwebtoken::Algorithm::RS256,
        ),
        _ => (
            jsonwebtoken::DecodingKey::from_ec_der(&publik),
            jsonwebtoken::Algorithm::ES256,
        ),
    };
    let mut v = jsonwebtoken::Validation::new(algoritma);
    v.set_audience(&[format!("{}/token", s.base)]);
    v.set_issuer(&[CLIENT_ID]);
    v.set_required_spec_claims(&["exp", "aud", "iss", "sub"]);
    v.validate_exp = false;
    let Ok(dec) = jsonwebtoken::decode::<Map<String, Value>>(jwt, &kunci, &v) else {
        return false;
    };
    dec.claims.get("sub").and_then(Value::as_str) == Some(CLIENT_ID)
        && dec
            .claims
            .get("jti")
            .and_then(Value::as_str)
            .is_some_and(|j| !j.is_empty())
}

impl Idp {
    fn publikasi(&self, kunci: Vec<Value>) {
        *self.s.jwks.lock().unwrap() = kunci;
    }

    fn jwks_hits(&self) -> usize {
        self.s.jwks_hits.load(Ordering::SeqCst)
    }

    /// Register an authorization code for the login that `alur` started, with an ID token signed
    /// as `opsi` says. The default token is a good one for `subjek` at time `sekarang`.
    fn kode(&self, alur: &Alur, subjek: &str, opsi: &TokenOpsi, sekarang: DateTime<Utc>) -> String {
        let t = sekarang.timestamp();
        let mut klaim = Map::new();
        for (k, v) in [
            ("iss", json!(self.base)),
            ("aud", json!(CLIENT_ID)),
            ("sub", json!(subjek)),
            ("nonce", json!(alur.nonce)),
            ("iat", json!(t)),
            ("exp", json!(t + 300)),
        ] {
            klaim.insert(k.to_owned(), v);
        }
        for (k, v) in &opsi.set {
            klaim.insert((*k).to_owned(), v.clone());
        }
        for k in &opsi.hapus {
            klaim.remove(*k);
        }
        let kunci = kunci();
        let (kid_bawaan, rsa) = match opsi.penanda {
            Penanda::A => ("rsa-a", Some(&kunci.a)),
            Penanda::B => ("rsa-b", Some(&kunci.b)),
            Penanda::Asing => ("rsa-a", Some(&kunci.asing)),
            Penanda::Ec => ("ec-1", None),
        };
        let alg = match opsi.alg {
            AlgUji::Rs256 => "RS256",
            AlgUji::Es256 => "ES256",
            AlgUji::Hs256 => "HS256",
            AlgUji::Tanpa => "none",
        };
        let mut header = json!({ "alg": alg, "typ": "JWT" });
        match opsi.kid {
            KidUji::Bawaan => header["kid"] = json!(kid_bawaan),
            KidUji::Tanpa => {}
            KidUji::Ganti(k) => header["kid"] = json!(k),
        }
        let id_token = if opsi.tanpa_id_token {
            String::new()
        } else {
            jws(&header, &klaim, |pesan| match opsi.alg {
                AlgUji::Rs256 => tanda_rsa(rsa.unwrap_or(&kunci.a), pesan),
                AlgUji::Es256 => tanda_ec(&kunci.ec, pesan),
                AlgUji::Hs256 => hmac::sign(
                    &hmac::Key::new(hmac::HMAC_SHA256, b"rahasia-hmac-penyerang-0123456789"),
                    pesan,
                )
                .as_ref()
                .to_vec(),
                AlgUji::Tanpa => Vec::new(),
            })
        };
        let kode = base64url_encode(&Uuid::new_v4().into_bytes());
        self.s.kode.lock().unwrap().insert(
            kode.clone(),
            CatatanKode {
                tantangan: alur.tantangan.clone(),
                id_token,
            },
        );
        kode
    }
}

// ============================================================================ the app under test

struct Konfig {
    peran: Vec<&'static str>,
    metode: MetodeAuthKlien,
    mfa_claim: Option<&'static str>,
    login_password: LoginPassword,
    sso_aktif: bool,
    algs: Vec<AlgIdToken>,
    /// Point the issuer at a port nothing listens on.
    idp_tidak_terjangkau: bool,
}

impl Default for Konfig {
    fn default() -> Self {
        Self {
            peran: vec!["operator"],
            metode: MetodeAuthKlien::SecretPost,
            mfa_claim: None,
            login_password: LoginPassword::Semua,
            sso_aktif: true,
            algs: vec![AlgIdToken::Rs256, AlgIdToken::Es256],
            idp_tidak_terjangkau: false,
        }
    }
}

struct Uji {
    app: Router,
    pool: PgPool,
    su: PgPool,
    redis: redis::Client,
    jam: Arc<Mutex<DateTime<Utc>>>,
    idp: Idp,
    ip: String,
    username: String,
    pengguna_id: Uuid,
}

fn brankas() -> Brankas {
    Brankas::dari_isi_kek(&"5a".repeat(32)).unwrap()
}

fn env(nama: &str) -> String {
    std::env::var(nama)
        .unwrap_or_else(|_| panic!("{nama} belum diset; jalankan lewat `make -C backend uji-pg`"))
}

/// An alur the mock can answer: what `mulai` put in the authorization URL.
struct Alur {
    state: String,
    nonce: String,
    tantangan: String,
    ikat: String,
}

struct Jawaban {
    status: StatusCode,
    headers: HeaderMap,
    json: Value,
}

impl Jawaban {
    fn lokasi(&self) -> String {
        self.headers
            .get(header::LOCATION)
            .map(|v| v.to_str().unwrap().to_owned())
            .unwrap_or_default()
    }

    /// The value of one `Set-Cookie`, attributes cut off.
    fn cookie(&self, nama: &str) -> Option<String> {
        self.set_cookie_penuh(nama).map(|v| {
            v.split(';')
                .next()
                .unwrap()
                .split_once('=')
                .unwrap()
                .1
                .to_owned()
        })
    }

    fn set_cookie_penuh(&self, nama: &str) -> Option<String> {
        self.headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find(|v| v.starts_with(&format!("{nama}=")))
            .map(str::to_owned)
    }
}

async fn siapkan(k: Konfig) -> Uji {
    let pool = PgPool::connect(&env("POOLROUTER_TEST_DATABASE_URL"))
        .await
        .expect("database");
    let su = PgPool::connect(&env("POOLROUTER_TEST_DATABASE_URL_SU"))
        .await
        .expect("database su");
    let redis_url = env("POOLROUTER_TEST_REDIS");

    let uid = Uuid::now_v7();
    let acak = uid.as_bytes();
    let ip = format!("10.{}.{}.{}", acak[10], acak[11], acak[12]);
    let username = format!("sso-{}", uid.simple());
    let hash = hash_password(PASSWORD, KebijakanPassword::f0(), ParameterArgon2::OWASP)
        .unwrap()
        .to_string();
    sqlx::query(
        "INSERT INTO admin_user (pengguna_id, username, password_hash) VALUES ($1, $2, $3)",
    )
    .bind(uid)
    .bind(&username)
    .bind(&hash)
    .execute(&pool)
    .await
    .unwrap();
    beri_peran(&pool, uid, &k.peran).await;

    let idp = jalankan_idp(k.metode).await;
    let jam = Arc::new(Mutex::new(t0()));
    let mut state = AdminState::baru(
        pool.clone(),
        AsalUi::baru(ASAL).unwrap(),
        PembatasLogin::baru(redis::Client::open(redis_url.clone()).unwrap(), KUNCI_HMAC),
        brankas(),
        redis::Client::open(redis_url.clone()).unwrap(),
    )
    .dengan_login_password(k.login_password)
    .dengan_jam(Arc::new({
        let jam = jam.clone();
        move || *jam.lock().unwrap()
    }));
    if k.sso_aktif {
        let issuer = if k.idp_tidak_terjangkau {
            let sementara = TcpListener::bind("127.0.0.1:0").await.unwrap();
            format!(
                "http://127.0.0.1:{}/idp",
                sementara.local_addr().unwrap().port()
            )
        } else {
            idp.base.clone()
        };
        let (client_secret, client_key) = match k.metode {
            MetodeAuthKlien::PrivateKeyJwt => {
                let kp =
                    EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &kunci().klien_ec)
                        .unwrap();
                *idp.s.klien_publik.lock().unwrap() =
                    Some((AlgUji::Es256, kp.public_key().as_ref().to_vec()));
                (None, Some(SecretString::from(pem_pkcs8(&kunci().klien_ec))))
            }
            _ => (Some(SecretString::from(CLIENT_SECRET.to_owned())), None),
        };
        let cfg = OidcConfig {
            issuer,
            client_id: CLIENT_ID.to_owned(),
            metode_auth: k.metode,
            client_secret,
            client_key,
            client_key_id: Some("kunci-klien-1".to_owned()),
            scope: "openid".to_owned(),
            subject_claim: "sub".to_owned(),
            mfa_claim: k.mfa_claim.map(|r| r.parse::<AturanKlaim>().unwrap()),
            algs: k.algs.clone(),
            ca_pem: None,
        };
        let layanan = Layanan::baru(
            &cfg,
            ASAL,
            redis::Client::open(redis_url.clone()).unwrap(),
            BatasCache::default(),
        )
        .expect("layanan oidc");
        state = state.dengan_oidc(layanan);
    }
    let app = router(state).layer(MockConnectInfo(SocketAddr::from(([203, 0, 113, 9], 4000))));
    Uji {
        app,
        pool,
        su,
        redis: redis::Client::open(redis_url).unwrap(),
        jam,
        idp,
        ip,
        username,
        pengguna_id: uid,
    }
}

async fn beri_peran(pool: &PgPool, pengguna: Uuid, peran: &[&str]) {
    if peran.is_empty() {
        return;
    }
    let penerbit = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO admin_user (pengguna_id, username, password_hash) VALUES ($1, $2, 'x')",
    )
    .bind(penerbit)
    .bind(format!("penerbit-{}", penerbit.simple()))
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, disetujui_oleh) \
         SELECT $1, unnest($2::text[]), $3, $3",
    )
    .bind(pengguna)
    .bind(peran)
    .bind(penerbit)
    .execute(pool)
    .await
    .unwrap();
}

impl Uji {
    fn sekarang(&self) -> DateTime<Utc> {
        *self.jam.lock().unwrap()
    }

    fn lanjut(&self, d: Duration) {
        *self.jam.lock().unwrap() += d;
    }

    async fn minta(
        &self,
        metode: Method,
        path: &str,
        cookie: Option<&str>,
        body: Option<Value>,
    ) -> Jawaban {
        self.minta_dari(metode, path, cookie, body, &self.ip).await
    }

    async fn minta_dari(
        &self,
        metode: Method,
        path: &str,
        cookie: Option<&str>,
        body: Option<Value>,
        ip: &str,
    ) -> Jawaban {
        let mut req = Request::builder()
            .method(metode)
            .uri(path)
            .header(header::ORIGIN, ASAL)
            .header("x-real-ip", ip);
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

    /// Start a login. `ikat` is the binding cookie the "browser" already holds, if any.
    async fn mulai(&self, kembali: Option<&str>, ikat: Option<&str>) -> (Jawaban, Option<Alur>) {
        let path = match kembali {
            Some(k) => format!(
                "{MULAI}?{}",
                serde_urlencoded::to_string([("kembali", k)]).unwrap()
            ),
            None => MULAI.to_owned(),
        };
        let cookie = ikat.map(|i| format!("{COOKIE_OIDC}={i}"));
        let j = self
            .minta(Method::GET, &path, cookie.as_deref(), None)
            .await;
        let alur =
            (j.status == StatusCode::FOUND && j.lokasi().starts_with(&self.idp.base)).then(|| {
                let url = reqwest::Url::parse(&j.lokasi()).unwrap();
                let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
                Alur {
                    state: q["state"].clone(),
                    nonce: q["nonce"].clone(),
                    tantangan: q["code_challenge"].clone(),
                    ikat: j.cookie(COOKIE_OIDC).expect("cookie pengikat"),
                }
            });
        (j, alur)
    }

    async fn callback(&self, query: &str, ikat: Option<&str>) -> Jawaban {
        let cookie = ikat.map(|i| format!("{COOKIE_OIDC}={i}"));
        self.minta(
            Method::GET,
            &format!("{CALLBACK}?{query}"),
            cookie.as_deref(),
            None,
        )
        .await
    }

    /// The whole browser trip for `subjek`: start, the provider issues a code, the callback.
    async fn masuk_sso(&self, kembali: Option<&str>, subjek: &str, opsi: &TokenOpsi) -> Jawaban {
        let (j, alur) = self.mulai(kembali, None).await;
        let alur = alur.unwrap_or_else(|| panic!("mulai gagal: {} {}", j.status, j.lokasi()));
        let kode = self.idp.kode(&alur, subjek, opsi, self.sekarang());
        self.callback(
            &serde_urlencoded::to_string([("code", kode.as_str()), ("state", alur.state.as_str())])
                .unwrap(),
            Some(&alur.ikat),
        )
        .await
    }

    async fn tautan(&self, pengguna: Uuid, subjek: &str) {
        sqlx::query(
            "INSERT INTO admin_user_sso (pengguna_id, issuer, subjek, ditautkan_oleh) VALUES ($1, $2, $3, $1)",
        )
        .bind(pengguna)
        .bind(&self.idp.base)
        .bind(subjek)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// A second account with the same password, optionally inactive.
    async fn pengguna_lain(&self, aktif: bool) -> Uuid {
        let id = Uuid::now_v7();
        let hash = hash_password(PASSWORD, KebijakanPassword::f0(), ParameterArgon2::OWASP)
            .unwrap()
            .to_string();
        sqlx::query("INSERT INTO admin_user (pengguna_id, username, password_hash, aktif) VALUES ($1, $2, $3, $4)")
            .bind(id)
            .bind(format!("sso-lain-{}", id.simple()))
            .bind(hash)
            .bind(aktif)
            .execute(&self.pool)
            .await
            .unwrap();
        beri_peran(&self.pool, id, &["operator"]).await;
        id
    }

    fn subjek() -> String {
        format!("sub-{}", Uuid::new_v4().simple())
    }

    /// The SSO rows of `audit_login` for this test's address and account (an account that also
    /// logged in with its password has password rows too; those are not what is asserted here).
    async fn baris_audit(&self, pengguna: Option<Uuid>) -> Vec<(String, String, Option<String>)> {
        sqlx::query_as(
            "SELECT hasil, metode, sesi_id FROM audit_login \
             WHERE sumber_ip = $1 AND pengguna_id IS NOT DISTINCT FROM $2 AND metode = 'sso' \
             ORDER BY terjadi_at, audit_id",
        )
        .bind(&self.ip)
        .bind(pengguna)
        .fetch_all(&self.su)
        .await
        .unwrap()
    }

    async fn teks_audit_login(&self) -> String {
        let baris: Vec<String> =
            sqlx::query_scalar("SELECT to_jsonb(a)::text FROM audit_login a WHERE sumber_ip = $1")
                .bind(&self.ip)
                .fetch_all(&self.su)
                .await
                .unwrap();
        baris.join("\n")
    }

    /// The SSO sessions of an account (`metode_login`, stamp).
    async fn sesi_db(&self, pengguna: Uuid) -> Vec<(String, Option<DateTime<Utc>>)> {
        sqlx::query_as(
            "SELECT metode_login, mfa_terverifikasi_at FROM admin_session \
             WHERE pengguna_id = $1 AND metode_login = 'sso'",
        )
        .bind(pengguna)
        .fetch_all(&self.su)
        .await
        .unwrap()
    }

    async fn catatan_redis(&self, state: &str) -> Option<String> {
        let hash: String = digest(&SHA256, state.as_bytes())
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let mut c = self.redis.get_multiplexed_async_connection().await.unwrap();
        redis::cmd("GET")
            .arg(format!("pr:oidc:{hash}"))
            .query_async(&mut c)
            .await
            .unwrap()
    }

    // ---- password login and TOTP, to prepare an account that has a second factor

    async fn sesi_password(&self) -> String {
        let j = self
            .minta(
                Method::POST,
                "/admin/v1/auth/login",
                None,
                Some(json!({ "username": self.username, "password": PASSWORD })),
            )
            .await;
        assert_eq!(
            j.status,
            StatusCode::NO_CONTENT,
            "login kata sandi: {}",
            j.json
        );
        format!("{COOKIE_SESI}={}", j.cookie(COOKIE_SESI).unwrap())
    }

    /// Enrol TOTP through the real endpoints; returns the base32 secret.
    async fn aktifkan_totp(&self) -> String {
        let cookie = self.sesi_password().await;
        self.aktifkan_totp_dengan(&cookie).await
    }

    /// Enrol TOTP on the account of an existing session `cookie`.
    async fn aktifkan_totp_dengan(&self, cookie: &str) -> String {
        let j = self
            .minta(
                Method::POST,
                "/admin/v1/auth/me/mfa/daftar",
                Some(cookie),
                Some(json!({ "password": PASSWORD })),
            )
            .await;
        assert_eq!(j.status, StatusCode::OK, "{}", j.json);
        let rahasia = j.json["rahasia_base32"].as_str().unwrap().to_owned();
        let j = self
            .minta(
                Method::POST,
                "/admin/v1/auth/me/mfa/daftar/konfirmasi",
                Some(cookie),
                Some(json!({ "kode_totp": self.kode(&rahasia) })),
            )
            .await;
        assert_eq!(j.status, StatusCode::OK, "{}", j.json);
        rahasia
    }

    fn kode(&self, rahasia: &str) -> String {
        totp::hitung(rahasia, (self.sekarang().timestamp() / 30) as u64)
    }

    fn kode_berikut(&self, rahasia: &str) -> String {
        self.lanjut(Duration::seconds(30));
        self.kode(rahasia)
    }
}

fn sesi_cookie(j: &Jawaban) -> String {
    format!(
        "{COOKIE_SESI}={}",
        j.cookie(COOKIE_SESI).expect("cookie sesi")
    )
}

// ============================================================================ login: the happy path

/// The whole flow for a linked account without TOTP: the authorization URL carries PKCE S256, the
/// state and the nonce, the binding cookie is `Lax` and holds no verifier, the callback issues a
/// `Strict` session cookie and redirects to `kembali`, and `getMe` says the login was SSO.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn login_sso_berhasil_menerbitkan_sesi_dan_mengalihkan_ke_kembali() {
    let u = siapkan(Konfig::default()).await;
    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;

    let (j, alur) = u.mulai(Some("/clients?tab=log"), None).await;
    let alur = alur.expect("mulai mengalihkan ke IdP");
    assert_eq!(j.status, StatusCode::FOUND);
    assert_eq!(j.headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    let url = reqwest::Url::parse(&j.lokasi()).unwrap();
    assert_eq!(url.path(), "/idp/authorize");
    let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
    assert_eq!(q["response_type"], "code");
    assert_eq!(q["client_id"], CLIENT_ID);
    assert_eq!(
        q["redirect_uri"],
        format!("{ASAL}/admin/v1/auth/oidc/callback")
    );
    assert_eq!(q["scope"], "openid");
    assert_eq!(q["code_challenge_method"], "S256");
    // 256-bit random values: 43 base64url characters.
    for v in [&q["state"], &q["nonce"], &q["code_challenge"]] {
        assert_eq!(v.len(), 43, "{v}");
    }
    assert_ne!(q["state"], q["nonce"]);

    // The binding cookie: `__Host-` rules, `Lax`, `HttpOnly`, ten minutes, no `Domain`.
    let sc = j.set_cookie_penuh(COOKIE_OIDC).unwrap();
    for attr in [
        "Path=/",
        "HttpOnly",
        "Secure",
        "SameSite=Lax",
        "Max-Age=600",
    ] {
        assert!(sc.contains(attr), "{sc}");
    }
    assert!(!sc.contains("Domain"), "{sc}");
    // The verifier lives in Redis only: not in the URL, not in a cookie.
    let catatan = u
        .catatan_redis(&alur.state)
        .await
        .expect("catatan di Redis");
    let catatan: Value = serde_json::from_str(&catatan).unwrap();
    let verifier = catatan["verifier"].as_str().unwrap();
    assert!(!j.lokasi().contains(verifier) && !sc.contains(verifier));
    assert_eq!(catatan["kembali"], "/clients?tab=log");
    assert_eq!(catatan["mode"], "login");
    assert_ne!(
        catatan["ikat"],
        json!(alur.ikat),
        "Redis menyimpan hash pengikat, bukan nilainya"
    );

    let kode = u
        .idp
        .kode(&alur, &subjek, &TokenOpsi::default(), u.sekarang());
    let j = u
        .callback(
            &serde_urlencoded::to_string([("code", kode.as_str()), ("state", alur.state.as_str())])
                .unwrap(),
            Some(&alur.ikat),
        )
        .await;
    assert_eq!(j.status, StatusCode::FOUND, "{}", j.lokasi());
    assert_eq!(j.lokasi(), "/clients?tab=log");
    assert_eq!(j.headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    let sc = j.set_cookie_penuh(COOKIE_SESI).expect("cookie sesi");
    for attr in ["Path=/", "HttpOnly", "Secure", "SameSite=Strict"] {
        assert!(sc.contains(attr), "{sc}");
    }
    assert!(!sc.contains("Domain"), "{sc}");
    assert!(
        u.catatan_redis(&alur.state).await.is_none(),
        "catatan dipakai sekali"
    );
    assert_eq!(u.idp.s.auth.lock().unwrap().as_slice(), ["post"]);

    // The session: method sso, no second factor stamp (no TOTP, nothing proven).
    assert_eq!(
        u.sesi_db(u.pengguna_id).await,
        vec![("sso".to_owned(), None)]
    );
    let me = u
        .minta(
            Method::GET,
            "/admin/v1/auth/me",
            Some(&sesi_cookie(&j)),
            None,
        )
        .await;
    assert_eq!(me.status, StatusCode::OK);
    assert_eq!(me.json["metode_login"], "sso");
    assert_eq!(me.json["sso"]["tertaut"], true);
    // The audit row: success, method sso, this session, and nothing that names the subject.
    let baris = u.baris_audit(Some(u.pengguna_id)).await;
    assert_eq!(baris.len(), 1);
    assert_eq!(
        (baris[0].0.as_str(), baris[0].1.as_str()),
        ("berhasil", "sso")
    );
    assert!(baris[0].2.is_some());
    assert!(!u.teks_audit_login().await.contains(&subjek));
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn kembali_bawaan_adalah_akar_dan_metode_auth_melaporkan_sso() {
    let u = siapkan(Konfig::default()).await;
    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;
    let j = u.masuk_sso(None, &subjek, &TokenOpsi::default()).await;
    assert_eq!(j.lokasi(), "/");
    let m = u
        .minta(Method::GET, "/admin/v1/auth/metode", None, None)
        .await;
    assert_eq!(m.json["sso"], true);

    let mati = siapkan(Konfig {
        sso_aktif: false,
        ..Konfig::default()
    })
    .await;
    let m = mati
        .minta(Method::GET, "/admin/v1/auth/metode", None, None)
        .await;
    assert_eq!(m.json["sso"], false);
    // With SSO off the operations do not exist for the caller: 404, never a redirect.
    assert_eq!(
        mati.minta(Method::GET, MULAI, None, None).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        mati.minta(
            Method::GET,
            &format!("{CALLBACK}?code=x&state=y"),
            None,
            None
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
}

/// Two tabs: the binding cookie is reused, so both flows finish, in any order.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn dua_tab_memakai_ulang_cookie_pengikat_dan_keduanya_selesai() {
    let u = siapkan(Konfig::default()).await;
    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;
    let (_, a) = u.mulai(Some("/a"), None).await;
    let a = a.unwrap();
    let (_, b) = u.mulai(Some("/b"), Some(&a.ikat)).await;
    let b = b.unwrap();
    assert_eq!(a.ikat, b.ikat, "cookie pengikat dipakai ulang");
    assert_ne!(a.state, b.state);
    for (alur, tujuan) in [(&b, "/b"), (&a, "/a")] {
        let kode = u
            .idp
            .kode(alur, &subjek, &TokenOpsi::default(), u.sekarang());
        let j = u
            .callback(
                &serde_urlencoded::to_string([
                    ("code", kode.as_str()),
                    ("state", alur.state.as_str()),
                ])
                .unwrap(),
                Some(&a.ikat),
            )
            .await;
        assert_eq!(j.lokasi(), tujuan);
    }
}

// ============================================================================ login: refusals

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn subjek_tak_dikenal_menjadi_baris_gagal_tanpa_pengguna_dan_tanpa_subjek() {
    let u = siapkan(Konfig::default()).await;
    let subjek = Uji::subjek();
    let j = u
        .masuk_sso(Some("/clients"), &subjek, &TokenOpsi::default())
        .await;
    assert_eq!(j.lokasi(), "/login?sso=akun_tidak_terdaftar");
    assert!(j.set_cookie_penuh(COOKIE_SESI).is_none());
    assert!(u.sesi_db(u.pengguna_id).await.is_empty());
    let baris = u.baris_audit(None).await;
    assert_eq!(baris.len(), 1, "{baris:?}");
    assert_eq!(
        (
            baris[0].0.as_str(),
            baris[0].1.as_str(),
            baris[0].2.as_deref()
        ),
        ("gagal", "sso", None)
    );
    assert!(!u.teks_audit_login().await.contains(&subjek));
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn pengguna_nonaktif_ditolak_dengan_jawaban_yang_sama_dan_baris_gagal() {
    let u = siapkan(Konfig::default()).await;
    let nonaktif = u.pengguna_lain(false).await;
    let subjek = Uji::subjek();
    u.tautan(nonaktif, &subjek).await;
    let j = u.masuk_sso(None, &subjek, &TokenOpsi::default()).await;
    assert_eq!(j.lokasi(), "/login?sso=akun_tidak_terdaftar");
    assert!(
        j.set_cookie_penuh(COOKIE_SESI).is_none() && j.set_cookie_penuh(COOKIE_PRA_SESI).is_none()
    );
    assert!(u.sesi_db(nonaktif).await.is_empty());
    let baris = u.baris_audit(Some(nonaktif)).await;
    assert_eq!(baris.len(), 1);
    assert_eq!((baris[0].0.as_str(), baris[0].1.as_str()), ("gagal", "sso"));
}

/// Every way an ID token can be wrong ends in `gagal`, with no session and no cookie.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn id_token_yang_salah_selalu_gagal_tanpa_sesi() {
    let u = siapkan(Konfig::default()).await;
    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;
    let t = u.sekarang().timestamp();
    let kasus: Vec<(&str, TokenOpsi)> = vec![
        (
            "nonce lain",
            TokenOpsi::default().dengan("nonce", json!("nonce-yang-salah")),
        ),
        ("tanpa nonce", TokenOpsi::default().tanpa("nonce")),
        (
            "aud lain",
            TokenOpsi::default().dengan("aud", json!("klien-lain")),
        ),
        (
            "aud daftar tanpa azp",
            TokenOpsi::default().dengan("aud", json!([CLIENT_ID, "lain"])),
        ),
        (
            "azp lain",
            TokenOpsi::default().dengan("azp", json!("lain")),
        ),
        (
            "iss lain",
            TokenOpsi::default().dengan("iss", json!("https://evil.example.test/idp")),
        ),
        (
            "kedaluwarsa",
            TokenOpsi::default().dengan("exp", json!(t - 120)),
        ),
        (
            "iat terlalu lama",
            TokenOpsi::default()
                .dengan("iat", json!(t - 700))
                .dengan("exp", json!(t + 900)),
        ),
        (
            "iat di masa depan",
            TokenOpsi::default().dengan("iat", json!(t + 600)),
        ),
        (
            "nbf di masa depan",
            TokenOpsi::default().dengan("nbf", json!(t + 600)),
        ),
        ("tanpa sub", TokenOpsi::default().tanpa("sub")),
        ("sub kosong", TokenOpsi::default().dengan("sub", json!(""))),
        (
            "sub bukan string",
            TokenOpsi::default().dengan("sub", json!(42)),
        ),
        (
            "alg none",
            TokenOpsi {
                alg: AlgUji::Tanpa,
                ..TokenOpsi::default()
            },
        ),
        (
            "alg HS256",
            TokenOpsi {
                alg: AlgUji::Hs256,
                ..TokenOpsi::default()
            },
        ),
        (
            "tanda tangan kunci asing",
            TokenOpsi {
                penanda: Penanda::Asing,
                ..TokenOpsi::default()
            },
        ),
        (
            "kid tak dikenal",
            TokenOpsi {
                kid: KidUji::Ganti("tidak-ada"),
                ..TokenOpsi::default()
            },
        ),
        (
            "tanpa id_token",
            TokenOpsi {
                tanpa_id_token: true,
                ..TokenOpsi::default()
            },
        ),
    ];
    for (nama, opsi) in kasus {
        let j = u.masuk_sso(None, &subjek, &opsi).await;
        assert_eq!(j.lokasi(), "/login?sso=gagal", "{nama}");
        assert!(j.set_cookie_penuh(COOKIE_SESI).is_none(), "{nama}");
    }
    assert!(u.sesi_db(u.pengguna_id).await.is_empty());
    // A good token still works afterwards: none of the above poisoned the cache or the account.
    let j = u.masuk_sso(None, &subjek, &TokenOpsi::default()).await;
    assert_eq!(j.lokasi(), "/");
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn es256_diterima_bila_diizinkan_dan_ditolak_bila_tidak() {
    let subjek = Uji::subjek();
    let u = siapkan(Konfig::default()).await;
    u.tautan(u.pengguna_id, &subjek).await;
    let j = u.masuk_sso(None, &subjek, &TokenOpsi::ec()).await;
    assert_eq!(j.lokasi(), "/", "ES256 diizinkan");

    let hanya_rsa = siapkan(Konfig {
        algs: vec![AlgIdToken::Rs256],
        ..Konfig::default()
    })
    .await;
    hanya_rsa.tautan(hanya_rsa.pengguna_id, &subjek).await;
    let j = hanya_rsa.masuk_sso(None, &subjek, &TokenOpsi::ec()).await;
    assert_eq!(j.lokasi(), "/login?sso=gagal", "ES256 tidak ada di daftar");
    let j = hanya_rsa
        .masuk_sso(None, &subjek, &TokenOpsi::default())
        .await;
    assert_eq!(j.lokasi(), "/");
}

/// A token with no `kid` is accepted only when exactly one published key could have signed it.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn token_tanpa_kid_diterima_hanya_bila_satu_kunci_yang_cocok() {
    let u = siapkan(Konfig::default()).await;
    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;
    let tanpa_kid = TokenOpsi {
        kid: KidUji::Tanpa,
        ..TokenOpsi::default()
    };
    // One RSA key and one EC key published: only the RSA key can verify RS256.
    assert_eq!(u.masuk_sso(None, &subjek, &tanpa_kid).await.lokasi(), "/");
    // Two RSA keys: ambiguous, refused.
    u.idp.publikasi(vec![
        jwk_rsa("rsa-a", &kunci().a),
        jwk_rsa("rsa-b", &kunci().b),
    ]);
    u.lanjut(Duration::minutes(10));
    assert_eq!(
        u.masuk_sso(None, &subjek, &tanpa_kid).await.lokasi(),
        "/login?sso=gagal"
    );
    // With the `kid` it is unambiguous again.
    assert_eq!(
        u.masuk_sso(None, &subjek, &TokenOpsi::default())
            .await
            .lokasi(),
        "/"
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn state_dipakai_ulang_gagal_dan_state_tak_dikenal_kedaluwarsa() {
    let u = siapkan(Konfig::default()).await;
    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;
    let (_, alur) = u.mulai(None, None).await;
    let alur = alur.unwrap();
    let kode = u
        .idp
        .kode(&alur, &subjek, &TokenOpsi::default(), u.sekarang());
    let query =
        serde_urlencoded::to_string([("code", kode.as_str()), ("state", alur.state.as_str())])
            .unwrap();
    assert_eq!(u.callback(&query, Some(&alur.ikat)).await.lokasi(), "/");
    // The same link again: it was used (a replay), so `gagal`, and no second session.
    let kode2 = u
        .idp
        .kode(&alur, &subjek, &TokenOpsi::default(), u.sekarang());
    let query2 =
        serde_urlencoded::to_string([("code", kode2.as_str()), ("state", alur.state.as_str())])
            .unwrap();
    let j = u.callback(&query2, Some(&alur.ikat)).await;
    assert_eq!(j.lokasi(), "/login?sso=gagal");
    assert_eq!(u.sesi_db(u.pengguna_id).await.len(), 1);
    // A state nobody issued (or one that expired): `kedaluwarsa`.
    let tak_dikenal = base64url_encode(&Uuid::new_v4().into_bytes()).repeat(2)[..43].to_owned();
    let j = u
        .callback(
            &serde_urlencoded::to_string([("code", "x"), ("state", tak_dikenal.as_str())]).unwrap(),
            Some(&alur.ikat),
        )
        .await;
    assert_eq!(j.lokasi(), "/login?sso=kedaluwarsa");
    // Nonsense in the state or no state at all is `gagal`.
    for q in [
        "code=x&state=pendek",
        "code=x",
        "",
        "state=%FF%FE",
        "error=access_denied",
    ] {
        assert_eq!(
            u.callback(q, Some(&alur.ikat)).await.lokasi(),
            "/login?sso=gagal",
            "{q}"
        );
    }
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn tanpa_cookie_pengikat_atau_dengan_cookie_orang_lain_gagal_dan_state_hangus() {
    let u = siapkan(Konfig::default()).await;
    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;
    for ikat in [None, Some("x".repeat(43)), Some("pendek".to_owned())] {
        let (_, alur) = u.mulai(None, None).await;
        let alur = alur.unwrap();
        let kode = u
            .idp
            .kode(&alur, &subjek, &TokenOpsi::default(), u.sekarang());
        let query =
            serde_urlencoded::to_string([("code", kode.as_str()), ("state", alur.state.as_str())])
                .unwrap();
        let j = u.callback(&query, ikat.as_deref()).await;
        assert_eq!(j.lokasi(), "/login?sso=gagal", "{ikat:?}");
        assert!(j.set_cookie_penuh(COOKIE_SESI).is_none());
        // The state was consumed by the failed attempt: the right browser cannot use it either.
        let j = u.callback(&query, Some(&alur.ikat)).await;
        assert_eq!(j.lokasi(), "/login?sso=gagal");
    }
    // Another browser's valid cookie (a different binding) does not match this flow either.
    let (_, lain) = u.mulai(None, None).await;
    let (_, alur) = u.mulai(None, None).await;
    let (lain, alur) = (lain.unwrap(), alur.unwrap());
    assert_ne!(lain.ikat, alur.ikat);
    let kode = u
        .idp
        .kode(&alur, &subjek, &TokenOpsi::default(), u.sekarang());
    let query =
        serde_urlencoded::to_string([("code", kode.as_str()), ("state", alur.state.as_str())])
            .unwrap();
    assert_eq!(
        u.callback(&query, Some(&lain.ikat)).await.lokasi(),
        "/login?sso=gagal"
    );
    assert!(u.sesi_db(u.pengguna_id).await.is_empty());
}

/// No open redirect: `kembali` is a same-origin path or the start is refused (422) before any
/// state is written and without any `Location`.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn kembali_yang_berbahaya_ditolak_dan_tidak_pernah_menjadi_location() {
    let u = siapkan(Konfig::default()).await;
    for salah in [
        "//evil.example.test",
        "///evil.example.test/x",
        "/\\evil.example.test",
        "\\\\evil.example.test",
        "https://evil.example.test/",
        "http://evil.example.test",
        "javascript:alert(1)",
        "evil.example.test/path",
        "/\t/evil.example.test",
        "/\n/evil.example.test",
        "/\r/evil.example.test",
        "/path\\..\\x",
        "/\u{0}",
        "",
        "/é",
    ] {
        let (j, alur) = u.mulai(Some(salah), None).await;
        assert_eq!(
            j.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{salah:?}: {}",
            j.lokasi()
        );
        assert!(alur.is_none() && j.lokasi().is_empty(), "{salah:?}");
        assert!(j.set_cookie_penuh(COOKIE_OIDC).is_none(), "{salah:?}");
        assert_eq!(j.json["errors"][0]["loc"], json!(["kembali"]));
    }
    // A percent-encoded double slash decodes to the same thing and is refused the same way.
    let j = u
        .minta(
            Method::GET,
            &format!("{MULAI}?kembali=%2F%2Fevil.example.test"),
            None,
            None,
        )
        .await;
    assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY);
    // Paths that are fine.
    for sah in ["/", "/clients", "/clients/ab12?tab=log&x=1", "/a#frag"] {
        let (j, alur) = u.mulai(Some(sah), None).await;
        assert!(alur.is_some(), "{sah}: {}", j.status);
    }
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn error_dari_idp_dipetakan_ke_himpunan_tertutup_dan_teksnya_dibuang() {
    let u = siapkan(Konfig::default()).await;
    let kasus = [
        ("access_denied", "ditolak_idp"),
        ("login_required", "ditolak_idp"),
        ("consent_required", "ditolak_idp"),
        ("server_error", "tidak_tersedia"),
        ("temporarily_unavailable", "tidak_tersedia"),
        ("invalid_request", "gagal"),
        ("invalid_scope", "gagal"),
        ("<script>alert(1)</script>", "gagal"),
    ];
    for (error, harapan) in kasus {
        let (_, alur) = u.mulai(None, None).await;
        let alur = alur.unwrap();
        let q = serde_urlencoded::to_string([
            ("error", error),
            ("error_description", "RAHASIA-DESKRIPSI-IDP-jangan-dicatat"),
            ("state", alur.state.as_str()),
        ])
        .unwrap();
        let j = u.callback(&q, Some(&alur.ikat)).await;
        assert_eq!(j.lokasi(), format!("/login?sso={harapan}"), "{error}");
        assert!(!j.lokasi().contains("RAHASIA"));
        // The state is spent by an error too.
        assert_eq!(
            u.callback(&q, Some(&alur.ikat)).await.lokasi(),
            "/login?sso=gagal"
        );
    }
    // An `error` without a valid state proves nothing: it is not trusted as an IdP answer.
    assert_eq!(
        u.callback("error=access_denied", None).await.lokasi(),
        "/login?sso=gagal"
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn token_endpoint_menolak_atau_gagal_dipetakan_tanpa_membaca_badan() {
    let u = siapkan(Konfig::default()).await;
    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;
    for (status, harapan) in [
        (400, "gagal"),
        (401, "gagal"),
        (500, "tidak_tersedia"),
        (503, "tidak_tersedia"),
        (429, "tidak_tersedia"),
    ] {
        *u.idp.s.token_status.lock().unwrap() = Some(status);
        let j = u.masuk_sso(None, &subjek, &TokenOpsi::default()).await;
        assert_eq!(j.lokasi(), format!("/login?sso={harapan}"), "{status}");
    }
    *u.idp.s.token_status.lock().unwrap() = None;
    assert_eq!(
        u.masuk_sso(None, &subjek, &TokenOpsi::default())
            .await
            .lokasi(),
        "/"
    );
}

// ============================================================================ the login state machine

/// An account with TOTP and an ID token that proves nothing: the code step, not a session.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn akun_dengan_totp_tanpa_bukti_mfa_idp_menempuh_langkah_kode() {
    let u = siapkan(Konfig::default()).await;
    let rahasia = u.aktifkan_totp().await;
    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;
    let j = u
        .masuk_sso(Some("/clients"), &subjek, &TokenOpsi::default())
        .await;
    assert_eq!(j.lokasi(), "/login?langkah=mfa");
    assert!(j.set_cookie_penuh(COOKIE_SESI).is_none(), "belum ada sesi");
    let pra = j.cookie(COOKIE_PRA_SESI).expect("cookie pra-sesi");
    // No `berhasil` row yet (a successful row needs a session).
    assert!(u.baris_audit(Some(u.pengguna_id)).await.is_empty());

    // A wrong code is a failed row of method sso.
    let salah = u
        .minta(
            Method::POST,
            "/admin/v1/auth/mfa",
            Some(&format!("{COOKIE_PRA_SESI}={pra}")),
            Some(json!({ "kode": "000000" })),
        )
        .await;
    assert_eq!(salah.status, StatusCode::UNAUTHORIZED);
    let kode = u.kode_berikut(&rahasia);
    let ok = u
        .minta(
            Method::POST,
            "/admin/v1/auth/mfa",
            Some(&format!("{COOKIE_PRA_SESI}={pra}")),
            Some(json!({ "kode": kode })),
        )
        .await;
    assert_eq!(ok.status, StatusCode::NO_CONTENT, "{}", ok.json);
    // The session says sso and carries the stamp of the code step; the audit rows say sso too.
    let sesi = u.sesi_db(u.pengguna_id).await;
    assert_eq!(sesi.len(), 1);
    assert_eq!(sesi[0].0, "sso");
    assert!(sesi[0].1.is_some());
    let me = u
        .minta(
            Method::GET,
            "/admin/v1/auth/me",
            Some(&sesi_cookie(&ok)),
            None,
        )
        .await;
    assert_eq!(me.json["metode_login"], "sso");
    let baris = u.baris_audit(Some(u.pengguna_id)).await;
    let hasil: Vec<(&str, &str)> = baris.iter().map(|b| (b.0.as_str(), b.1.as_str())).collect();
    assert_eq!(hasil, [("gagal", "sso"), ("berhasil", "sso")]);
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn bukti_mfa_di_id_token_melewati_langkah_kode_dan_memberi_stempel() {
    let u = siapkan(Konfig {
        mfa_claim: Some("amr contains otp"),
        ..Konfig::default()
    })
    .await;
    u.aktifkan_totp().await;
    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;
    let sebelum = u.sekarang();
    let opsi = TokenOpsi::default().dengan("amr", json!(["pwd", "otp"]));
    let j = u.masuk_sso(None, &subjek, &opsi).await;
    assert_eq!(j.lokasi(), "/");
    assert!(j.set_cookie_penuh(COOKIE_PRA_SESI).is_none());
    let sesi = u.sesi_db(u.pengguna_id).await;
    assert_eq!(
        sesi,
        vec![("sso".to_owned(), Some(sebelum))],
        "stempel = sekarang"
    );

    // The claim is there but does not satisfy the rule: the code step applies.
    let opsi = TokenOpsi::default().dengan("amr", json!(["pwd"]));
    let j = u.masuk_sso(None, &subjek, &opsi).await;
    assert_eq!(j.lokasi(), "/login?langkah=mfa");
    // No claim at all: same.
    let j = u.masuk_sso(None, &subjek, &TokenOpsi::default()).await;
    assert_eq!(j.lokasi(), "/login?langkah=mfa");
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn akun_tanpa_totp_mendapat_sesi_tanpa_stempel_dan_bukti_idp_memberi_stempel() {
    let u = siapkan(Konfig {
        mfa_claim: Some("acr equals aal2"),
        ..Konfig::default()
    })
    .await;
    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;
    assert_eq!(
        u.masuk_sso(None, &subjek, &TokenOpsi::default())
            .await
            .lokasi(),
        "/"
    );
    let opsi = TokenOpsi::default().dengan("acr", json!("aal2"));
    assert_eq!(u.masuk_sso(None, &subjek, &opsi).await.lokasi(), "/");
    let mut sesi = u.sesi_db(u.pengguna_id).await;
    sesi.sort_by_key(|s| s.1);
    assert_eq!(sesi.len(), 2);
    assert!(sesi[0].1.is_none() && sesi[1].1 == Some(u.sekarang()));
}

// ============================================================================ the identity provider is down

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn idp_mati_mengalihkan_ke_tidak_tersedia_dan_ttetap_ada_stale_if_error() {
    let u = siapkan(Konfig::default()).await;
    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;
    // Warm the discovery cache with a good start.
    assert!(u.mulai(None, None).await.1.is_some());
    let hits = u.idp.s.penemuan_hits.load(Ordering::SeqCst);
    assert_eq!(hits, 1);
    // Fresh for an hour: no refetch.
    u.lanjut(Duration::minutes(59));
    assert!(u.mulai(None, None).await.1.is_some());
    assert_eq!(u.idp.s.penemuan_hits.load(Ordering::SeqCst), 1);

    // The provider goes down. Past the hour the refresh fails and the cached copy serves (stale).
    u.idp.s.mati.store(true, Ordering::SeqCst);
    u.lanjut(Duration::hours(2));
    let (j, alur) = u.mulai(None, None).await;
    assert!(alur.is_some(), "stale-if-error: {}", j.lokasi());
    assert_eq!(u.idp.s.penemuan_hits.load(Ordering::SeqCst), 2);
    // Past 24 hours the stale copy is too old.
    u.lanjut(Duration::hours(25));
    let (j, alur) = u.mulai(None, None).await;
    assert!(alur.is_none());
    assert_eq!(
        (j.status, j.lokasi().as_str()),
        (StatusCode::FOUND, "/login?sso=tidak_tersedia")
    );
    // Back up: SSO works again with no restart, once the 10 s memory of the failed fetch has passed.
    u.idp.s.mati.store(false, Ordering::SeqCst);
    u.lanjut(Duration::seconds(11));
    assert_eq!(
        u.masuk_sso(None, &subjek, &TokenOpsi::default())
            .await
            .lokasi(),
        "/"
    );
}

/// A failed discovery is remembered for 10 s on the injected clock: requests that come meanwhile do not fetch again (an outage
/// would otherwise queue them behind the 3 s timeout, one by one), the stale copy keeps serving, and the first request after the
/// window tries the provider again.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn discovery_gagal_diingat_10_detik_lalu_dicoba_lagi() {
    let u = siapkan(Konfig::default()).await;
    // cold start with the provider down: the first request pays one fetch, the next ones none
    u.idp.s.mati.store(true, Ordering::SeqCst);
    for _ in 0..3 {
        let (j, alur) = u.mulai(None, None).await;
        assert!(alur.is_none());
        assert_eq!(j.lokasi(), "/login?sso=tidak_tersedia");
    }
    assert_eq!(
        u.idp.s.penemuan_hits.load(Ordering::SeqCst),
        1,
        "tiga permintaan, satu pengambilan"
    );
    // still inside the window, 9 s later
    u.lanjut(Duration::seconds(9));
    assert!(u.mulai(None, None).await.1.is_none());
    assert_eq!(u.idp.s.penemuan_hits.load(Ordering::SeqCst), 1);
    // past the window: one more try, still down
    u.lanjut(Duration::seconds(2));
    assert!(u.mulai(None, None).await.1.is_none());
    assert_eq!(u.idp.s.penemuan_hits.load(Ordering::SeqCst), 2);
    // back up: works again as soon as the window has passed
    u.idp.s.mati.store(false, Ordering::SeqCst);
    u.lanjut(Duration::seconds(11));
    assert!(u.mulai(None, None).await.1.is_some());
    assert_eq!(u.idp.s.penemuan_hits.load(Ordering::SeqCst), 3);

    // with a stale copy the window does not take it away: an hour later, down again, two requests, one fetch, both served
    u.idp.s.mati.store(true, Ordering::SeqCst);
    u.lanjut(Duration::hours(2));
    assert!(u.mulai(None, None).await.1.is_some(), "stale-if-error");
    assert!(
        u.mulai(None, None).await.1.is_some(),
        "stale-if-error di dalam jendela"
    );
    assert_eq!(
        u.idp.s.penemuan_hits.load(Ordering::SeqCst),
        4,
        "dua permintaan, satu pengambilan"
    );
}

/// The same for the JWKS: a failed fetch is remembered for 10 s, then tried again.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn jwks_gagal_diingat_10_detik_lalu_dicoba_lagi() {
    let u = siapkan(Konfig::default()).await;
    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;
    u.idp.s.jwks_mati.store(true, Ordering::SeqCst);
    for _ in 0..3 {
        let hasil = u.masuk_sso(None, &subjek, &TokenOpsi::default()).await;
        assert_ne!(hasil.lokasi(), "/", "JWKS mati: tidak boleh masuk");
    }
    assert_eq!(u.idp.jwks_hits(), 1, "tiga login, satu pengambilan JWKS");
    u.lanjut(Duration::seconds(11));
    let _ = u.masuk_sso(None, &subjek, &TokenOpsi::default()).await;
    assert_eq!(u.idp.jwks_hits(), 2);
    // back up: the login works as soon as the window has passed, and a cache hit never waits for the marker
    u.idp.s.jwks_mati.store(false, Ordering::SeqCst);
    u.lanjut(Duration::seconds(11));
    assert_eq!(
        u.masuk_sso(None, &subjek, &TokenOpsi::default())
            .await
            .lokasi(),
        "/"
    );
    assert_eq!(u.idp.jwks_hits(), 3);
    u.idp.s.jwks_mati.store(true, Ordering::SeqCst);
    assert_eq!(
        u.masuk_sso(None, &subjek, &TokenOpsi::default())
            .await
            .lokasi(),
        "/",
        "kunci sudah di cache: JWKS yang mati tidak dipakai"
    );
    assert_eq!(u.idp.jwks_hits(), 3);
}

/// The service starts, and everything that is not SSO works, with an unreachable issuer: building
/// the client does no network call (so `/readyz` and the downstream API never depend on it).
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn idp_tidak_terjangkau_tidak_menghalangi_start_dan_login_kata_sandi() {
    let u = siapkan(Konfig {
        idp_tidak_terjangkau: true,
        ..Konfig::default()
    })
    .await;
    assert_eq!(u.idp.s.penemuan_hits.load(Ordering::SeqCst), 0);
    // Password login is untouched.
    let cookie = u.sesi_password().await;
    let me = u
        .minta(Method::GET, "/admin/v1/auth/me", Some(&cookie), None)
        .await;
    assert_eq!(me.status, StatusCode::OK);
    // The SSO start says so, politely, and a callback with a real state but a dead provider too.
    let (j, alur) = u.mulai(None, None).await;
    assert!(alur.is_none());
    assert_eq!(
        (j.status, j.lokasi().as_str()),
        (StatusCode::FOUND, "/login?sso=tidak_tersedia")
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn discovery_dengan_issuer_lain_ditolak() {
    let u = siapkan(Konfig::default()).await;
    *u.idp.s.issuer_dok.lock().unwrap() = Some("https://evil.example.test/idp".to_owned());
    let (j, alur) = u.mulai(None, None).await;
    assert!(alur.is_none());
    assert_eq!(j.lokasi(), "/login?sso=tidak_tersedia");
}

// ============================================================================ JWKS cache

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn kid_baru_memicu_satu_refetch_paling_sering_sekali_per_60_detik() {
    let u = siapkan(Konfig::default()).await;
    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;
    let dengan_b = TokenOpsi {
        penanda: Penanda::B,
        ..TokenOpsi::default()
    };
    assert_eq!(
        u.masuk_sso(None, &subjek, &TokenOpsi::default())
            .await
            .lokasi(),
        "/"
    );
    assert_eq!(u.idp.jwks_hits(), 1);
    // A cache hit costs no fetch.
    assert_eq!(
        u.masuk_sso(None, &subjek, &TokenOpsi::default())
            .await
            .lokasi(),
        "/"
    );
    assert_eq!(u.idp.jwks_hits(), 1);

    // The provider rotates: `rsa-b` replaces `rsa-a`. Inside the cooldown the unknown kid fails and
    // nothing is fetched.
    u.idp.publikasi(vec![
        jwk_rsa("rsa-b", &kunci().b),
        jwk_ec("ec-1", kunci().ec.public_key().as_ref()),
    ]);
    assert_eq!(
        u.masuk_sso(None, &subjek, &dengan_b).await.lokasi(),
        "/login?sso=gagal"
    );
    assert_eq!(u.idp.jwks_hits(), 1, "tidak ada refetch di dalam 60 detik");
    // After the cooldown one refetch finds the new key.
    u.lanjut(Duration::seconds(61));
    assert_eq!(u.masuk_sso(None, &subjek, &dengan_b).await.lokasi(), "/");
    assert_eq!(u.idp.jwks_hits(), 2);
    // The old key is gone from the set: its tokens fail, and a flood of them refetches only once
    // per minute.
    u.lanjut(Duration::seconds(61));
    for _ in 0..3 {
        assert_eq!(
            u.masuk_sso(None, &subjek, &TokenOpsi::default())
                .await
                .lokasi(),
            "/login?sso=gagal"
        );
    }
    assert_eq!(u.idp.jwks_hits(), 3);
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn refetch_serentak_untuk_kid_yang_sama_hanya_satu_kali() {
    let u = siapkan(Konfig::default()).await;
    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;
    assert_eq!(
        u.masuk_sso(None, &subjek, &TokenOpsi::default())
            .await
            .lokasi(),
        "/"
    );
    u.idp.publikasi(vec![
        jwk_rsa("rsa-b", &kunci().b),
        jwk_ec("ec-1", kunci().ec.public_key().as_ref()),
    ]);
    u.lanjut(Duration::seconds(61));
    let dengan_b = TokenOpsi {
        penanda: Penanda::B,
        ..TokenOpsi::default()
    };
    let mut alur = Vec::new();
    for _ in 0..4 {
        let (_, a) = u.mulai(None, None).await;
        let a = a.unwrap();
        let kode = u.idp.kode(&a, &subjek, &dengan_b, u.sekarang());
        let q = serde_urlencoded::to_string([("code", kode.as_str()), ("state", a.state.as_str())])
            .unwrap();
        alur.push((q, a.ikat));
    }
    let (a, b, c, d) = tokio::join!(
        u.callback(&alur[0].0, Some(&alur[0].1)),
        u.callback(&alur[1].0, Some(&alur[1].1)),
        u.callback(&alur[2].0, Some(&alur[2].1)),
        u.callback(&alur[3].0, Some(&alur[3].1)),
    );
    let hasil = [a.lokasi(), b.lokasi(), c.lokasi(), d.lokasi()];
    assert!(hasil.iter().all(|l| l == "/"), "{hasil:?}");
    assert_eq!(
        u.idp.jwks_hits(),
        2,
        "satu pengambilan awal dan satu refetch bersama"
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn umur_cache_jwks_mengikuti_cache_control_dibatasi_lima_menit_sampai_satu_jam() {
    let u = siapkan(Konfig::default()).await;
    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;
    // max-age=1 is clamped up to five minutes: still cached at 4:59, refetched after 5:00.
    *u.idp.s.cache_control.lock().unwrap() = Some("public, max-age=1".to_owned());
    assert_eq!(
        u.masuk_sso(None, &subjek, &TokenOpsi::default())
            .await
            .lokasi(),
        "/"
    );
    u.lanjut(Duration::seconds(299));
    assert_eq!(
        u.masuk_sso(None, &subjek, &TokenOpsi::default())
            .await
            .lokasi(),
        "/"
    );
    assert_eq!(u.idp.jwks_hits(), 1);
    u.lanjut(Duration::seconds(2));
    assert_eq!(
        u.masuk_sso(None, &subjek, &TokenOpsi::default())
            .await
            .lokasi(),
        "/"
    );
    assert_eq!(u.idp.jwks_hits(), 2);
    // max-age=999999 is clamped down to one hour.
    *u.idp.s.cache_control.lock().unwrap() = Some("max-age=999999".to_owned());
    u.lanjut(Duration::minutes(6));
    assert_eq!(
        u.masuk_sso(None, &subjek, &TokenOpsi::default())
            .await
            .lokasi(),
        "/"
    );
    assert_eq!(u.idp.jwks_hits(), 3);
    u.lanjut(Duration::minutes(59));
    assert_eq!(
        u.masuk_sso(None, &subjek, &TokenOpsi::default())
            .await
            .lokasi(),
        "/"
    );
    assert_eq!(u.idp.jwks_hits(), 3);
    u.lanjut(Duration::minutes(2));
    assert_eq!(
        u.masuk_sso(None, &subjek, &TokenOpsi::default())
            .await
            .lokasi(),
        "/"
    );
    assert_eq!(u.idp.jwks_hits(), 4);
}

// ============================================================================ client authentication

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn client_secret_basic_dan_private_key_jwt_dipakai_sesuai_konfigurasi() {
    for (metode, cara) in [
        (MetodeAuthKlien::SecretBasic, "basic"),
        (MetodeAuthKlien::PrivateKeyJwt, "assertion"),
    ] {
        let u = siapkan(Konfig {
            metode,
            ..Konfig::default()
        })
        .await;
        let subjek = Uji::subjek();
        u.tautan(u.pengguna_id, &subjek).await;
        let j = u.masuk_sso(None, &subjek, &TokenOpsi::default()).await;
        assert_eq!(j.lokasi(), "/", "{cara}");
        assert_eq!(u.idp.s.auth.lock().unwrap().as_slice(), [cara], "{cara}");
    }
}

// ============================================================================ rate limit

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn navigasi_sso_dibatasi_per_alamat_ip() {
    let u = siapkan(Konfig::default()).await;
    let mut pertama_ditolak = None;
    for n in 1..=70 {
        let j = u
            .minta(Method::GET, &format!("{CALLBACK}?state=pendek"), None, None)
            .await;
        if j.status == StatusCode::TOO_MANY_REQUESTS {
            pertama_ditolak = Some(n);
            assert!(j.headers.get(header::RETRY_AFTER).is_some());
            assert_eq!(j.json["code"], "login_rate_limited");
            break;
        }
        assert_eq!(j.status, StatusCode::FOUND);
    }
    assert_eq!(pertama_ditolak, Some(61), "enam puluh per menit per alamat");
    // `mulai` shares the bucket, and another address is unaffected.
    assert_eq!(
        u.minta(Method::GET, MULAI, None, None).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
    let lain = u
        .minta_dari(Method::GET, MULAI, None, None, "198.51.100.77")
        .await;
    assert_eq!(lain.status, StatusCode::FOUND);
}

// ============================================================================ linking

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn menautkan_dari_halaman_akun_butuh_kata_sandi_lalu_alur_oidc_mode_tautkan() {
    let u = siapkan(Konfig::default()).await;
    let cookie = u.sesi_password().await;
    let subjek = Uji::subjek();

    // Without a session, with a wrong password: nothing is started.
    let j = u
        .minta(
            Method::POST,
            TAUTKAN,
            None,
            Some(json!({ "password": PASSWORD })),
        )
        .await;
    assert_eq!(j.status, StatusCode::UNAUTHORIZED);
    let j = u
        .minta(
            Method::POST,
            TAUTKAN,
            Some(&cookie),
            Some(json!({ "password": "salah-sekali-bukan" })),
        )
        .await;
    assert_eq!(
        (j.status, j.json["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("reauthentication_failed"))
    );
    assert!(j.set_cookie_penuh(COOKIE_OIDC).is_none());
    let j = u
        .minta(
            Method::POST,
            TAUTKAN,
            Some(&cookie),
            Some(json!({ "password": PASSWORD, "x": 1 })),
        )
        .await;
    assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY);

    let j = u
        .minta(
            Method::POST,
            TAUTKAN,
            Some(&cookie),
            Some(json!({ "password": PASSWORD })),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
    let url = reqwest::Url::parse(j.json["url"].as_str().unwrap()).unwrap();
    assert_eq!(url.path(), "/idp/authorize");
    let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let ikat = j.cookie(COOKIE_OIDC).expect("cookie pengikat dari POST");
    let catatan: Value =
        serde_json::from_str(&u.catatan_redis(&q["state"]).await.unwrap()).unwrap();
    assert_eq!(catatan["mode"], "tautkan");
    assert_eq!(catatan["pengguna_id"], json!(u.pengguna_id));
    let alur = Alur {
        state: q["state"].clone(),
        nonce: q["nonce"].clone(),
        tantangan: q["code_challenge"].clone(),
        ikat: ikat.clone(),
    };

    // The callback needs no session cookie (it arrives cross-site); it links and goes back to the
    // account page.
    let kode = u
        .idp
        .kode(&alur, &subjek, &TokenOpsi::default(), u.sekarang());
    let hasil = u
        .callback(
            &serde_urlencoded::to_string([("code", kode.as_str()), ("state", alur.state.as_str())])
                .unwrap(),
            Some(&ikat),
        )
        .await;
    assert_eq!(hasil.lokasi(), "/keamanan?sso=tertaut");
    assert!(
        hasil.set_cookie_penuh(COOKIE_SESI).is_none(),
        "tautkan tidak menerbitkan sesi"
    );
    let tersimpan: (String, String, Uuid) = sqlx::query_as(
        "SELECT issuer, subjek, ditautkan_oleh FROM admin_user_sso WHERE pengguna_id = $1",
    )
    .bind(u.pengguna_id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(
        tersimpan,
        (u.idp.base.clone(), subjek.clone(), u.pengguna_id)
    );
    let me = u
        .minta(Method::GET, "/admin/v1/auth/me", Some(&cookie), None)
        .await;
    assert_eq!(me.json["sso"]["tertaut"], true);
    assert_eq!(me.json["metode_login"], "password");
    // Audit: the account itself as actor and target, this session, the role it acted under, and
    // no subject anywhere in the row.
    let (n, peran, sesi_id, filter): (i64, String, String, String) = sqlx::query_as(
        "SELECT count(*) OVER (), peran, sesi_id, filter_kueri::text FROM audit_akses \
         WHERE aksi = 'tautkan_sso' AND target_pengguna_id = $1 AND pengguna_id = $1 AND hasil = 'diizinkan'",
    )
    .bind(u.pengguna_id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!((n, peran.as_str()), (1, "operator"));
    assert!(!sesi_id.is_empty() && !filter.contains(&subjek));
    // The wrong password left a `ditolak` row of the same action.
    let ditolak: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_akses WHERE aksi = 'tautkan_sso' AND pengguna_id = $1 AND hasil = 'ditolak'")
        .bind(u.pengguna_id)
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert_eq!(ditolak, 1);

    // Already linked: 409, and it costs no password check.
    let j = u
        .minta(
            Method::POST,
            TAUTKAN,
            Some(&cookie),
            Some(json!({ "password": PASSWORD })),
        )
        .await;
    assert_eq!(
        (
            j.status,
            j.json["code"].as_str(),
            j.json["errors"][0]["type"].as_str()
        ),
        (
            StatusCode::CONFLICT,
            Some("sso_state_conflict"),
            Some("already_linked")
        )
    );
    // And the linked identity now logs in.
    assert_eq!(
        u.masuk_sso(None, &subjek, &TokenOpsi::default())
            .await
            .lokasi(),
        "/"
    );
}

/// A stolen session plus the password must not be enough to attach the attacker's identity to a
/// TOTP account: link mode asks for a fresh MFA step-up like the other sensitive operations. An
/// account without TOTP passes (covered by the link test above, which has none).
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn menautkan_butuh_mfa_segar_bagi_pengguna_ber_totp() {
    let u = siapkan(Konfig::default()).await;
    let cookie = u.sesi_password().await;
    let rahasia = u.aktifkan_totp_dengan(&cookie).await;
    // The session's stamp is an hour old.
    sqlx::query("UPDATE admin_session SET mfa_terverifikasi_at = $1 WHERE pengguna_id = $2")
        .bind(u.sekarang() - Duration::hours(1))
        .bind(u.pengguna_id)
        .execute(&u.su)
        .await
        .unwrap();

    let j = u
        .minta(
            Method::POST,
            TAUTKAN,
            Some(&cookie),
            Some(json!({ "password": PASSWORD })),
        )
        .await;
    assert_eq!(
        (j.status, j.json["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("mfa_required")),
        "{}",
        j.json
    );
    assert!(
        j.set_cookie_penuh(COOKIE_OIDC).is_none(),
        "tidak ada alur yang dimulai"
    );
    // The refusal is not a password guess: it takes no limiter slot, so a user who cancels the
    // step-up over and over is never locked out of logging in.
    for _ in 0..6 {
        let j = u
            .minta(
                Method::POST,
                TAUTKAN,
                Some(&cookie),
                Some(json!({ "password": PASSWORD })),
            )
            .await;
        assert_eq!(
            (j.status, j.json["code"].as_str()),
            (StatusCode::FORBIDDEN, Some("mfa_required"))
        );
    }

    // A fresh code stamps the session; the same request then starts the flow.
    let ok = u
        .minta(
            Method::POST,
            "/admin/v1/auth/me/mfa/verifikasi",
            Some(&cookie),
            Some(json!({ "kode": u.kode_berikut(&rahasia) })),
        )
        .await;
    assert_eq!(ok.status, StatusCode::NO_CONTENT, "{}", ok.json);
    let j = u
        .minta(
            Method::POST,
            TAUTKAN,
            Some(&cookie),
            Some(json!({ "password": PASSWORD })),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
    assert!(j.json["url"].as_str().is_some());
}

/// The step-up and the password are two separate gates: a TOTP user whose stamp is fresh still has to type the right password
/// to start a link. Found in a live check: the wrong password with a fresh stamp is `reautentikasi_gagal` (403), not a started
/// flow and not `mfa_diperlukan`, and it leaves a `ditolak` audit row.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn menautkan_dengan_kata_sandi_salah_saat_stempel_segar_403_reautentikasi_gagal() {
    let u = siapkan(Konfig::default()).await;
    let cookie = u.sesi_password().await;
    let rahasia = u.aktifkan_totp_dengan(&cookie).await;
    // a fresh code: the stamp is now
    let ok = u
        .minta(
            Method::POST,
            "/admin/v1/auth/me/mfa/verifikasi",
            Some(&cookie),
            Some(json!({ "kode": u.kode_berikut(&rahasia) })),
        )
        .await;
    assert_eq!(ok.status, StatusCode::NO_CONTENT, "{}", ok.json);

    let j = u
        .minta(
            Method::POST,
            TAUTKAN,
            Some(&cookie),
            Some(json!({ "password": "kata-sandi-yang-salah-sekali" })),
        )
        .await;
    assert_eq!(
        (j.status, j.json["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("reauthentication_failed")),
        "{}",
        j.json
    );
    assert!(
        j.set_cookie_penuh(COOKIE_OIDC).is_none(),
        "tidak ada alur yang dimulai"
    );
    let ditolak: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_akses WHERE aksi = 'tautkan_sso' AND pengguna_id = $1 AND hasil = 'ditolak'",
    )
    .bind(u.pengguna_id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(ditolak, 1);
    // the right password still works afterwards (the stamp was not spent)
    let j = u
        .minta(
            Method::POST,
            TAUTKAN,
            Some(&cookie),
            Some(json!({ "password": PASSWORD })),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
}

/// Start a link on `cookie`, let the "user" reach the identity provider, then run `mid` (the thing
/// that happens while he is there) and finish the callback. Asserts the link was refused with
/// `gagal` and left no link row and no audit row.
async fn tautan_ditolak_bila(mid: impl AsyncFnOnce(&Uji, &str)) {
    let u = siapkan(Konfig::default()).await;
    let cookie = u.sesi_password().await;
    let j = u
        .minta(
            Method::POST,
            TAUTKAN,
            Some(&cookie),
            Some(json!({ "password": PASSWORD })),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
    let url = reqwest::Url::parse(j.json["url"].as_str().unwrap()).unwrap();
    let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let ikat = j.cookie(COOKIE_OIDC).unwrap();
    let alur = Alur {
        state: q["state"].clone(),
        nonce: q["nonce"].clone(),
        tantangan: q["code_challenge"].clone(),
        ikat: ikat.clone(),
    };
    mid(&u, &cookie).await;

    let subjek = Uji::subjek();
    let kode = u
        .idp
        .kode(&alur, &subjek, &TokenOpsi::default(), u.sekarang());
    let hasil = u
        .callback(
            &serde_urlencoded::to_string([("code", kode.as_str()), ("state", alur.state.as_str())])
                .unwrap(),
            Some(&ikat),
        )
        .await;
    assert_eq!(hasil.lokasi(), "/keamanan?sso=gagal");
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM admin_user_sso WHERE pengguna_id = $1")
        .bind(u.pengguna_id)
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert_eq!(n, 0, "tidak ada tautan");
    let diaudit: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_akses WHERE aksi = 'tautkan_sso' AND hasil = 'diizinkan' AND pengguna_id = $1")
        .bind(u.pengguna_id)
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert_eq!(diaudit, 0);
}

/// The identity provider round trip can outlive the session that asked for the link: a logout or
/// a revocation in between must cancel it.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn tautan_gagal_bila_sesi_yang_memulai_sudah_dicabut_sebelum_callback() {
    tautan_ditolak_bila(async |u, cookie| {
        // The user logs out (or an admin revokes the session) while at the identity provider.
        let keluar = u.minta(Method::POST, LOGOUT, Some(cookie), None).await;
        assert_eq!(keluar.status, StatusCode::NO_CONTENT);
    })
    .await;
}

/// A session past its absolute limit is not an active session, whether or not its row is gone yet.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn tautan_gagal_bila_sesi_yang_memulai_sudah_kedaluwarsa_sebelum_callback() {
    tautan_ditolak_bila(async |u, _| {
        sqlx::query("UPDATE admin_session SET kedaluwarsa_at = $1 WHERE pengguna_id = $2")
            .bind(u.sekarang() - Duration::seconds(1))
            .bind(u.pengguna_id)
            .execute(&u.su)
            .await
            .unwrap();
    })
    .await;
}

/// Link mode makes the identity provider authenticate the user again, whatever session it holds
/// for the browser; login mode leaves that to the provider.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn url_otorisasi_mode_tautkan_memaksa_login_ulang_dan_mode_masuk_tidak() {
    let u = siapkan(Konfig::default()).await;
    let (masuk, alur) = u.mulai(None, None).await;
    assert!(alur.is_some(), "login mode starts");
    let url = reqwest::Url::parse(&masuk.lokasi()).unwrap();
    assert!(!url.query_pairs().any(|(k, _)| k == "prompt"));

    let cookie = u.sesi_password().await;
    let j = u
        .minta(
            Method::POST,
            TAUTKAN,
            Some(&cookie),
            Some(json!({ "password": PASSWORD })),
        )
        .await;
    let url = reqwest::Url::parse(j.json["url"].as_str().unwrap()).unwrap();
    let prompt: Vec<String> = url
        .query_pairs()
        .filter(|(k, _)| k == "prompt")
        .map(|(_, v)| v.into_owned())
        .collect();
    assert_eq!(prompt, ["login"]);
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn mode_tautkan_menolak_identitas_yang_sudah_milik_akun_lain() {
    let u = siapkan(Konfig::default()).await;
    let pemilik = u.pengguna_lain(true).await;
    let subjek = Uji::subjek();
    u.tautan(pemilik, &subjek).await;
    let cookie = u.sesi_password().await;
    let j = u
        .minta(
            Method::POST,
            TAUTKAN,
            Some(&cookie),
            Some(json!({ "password": PASSWORD })),
        )
        .await;
    let url = reqwest::Url::parse(j.json["url"].as_str().unwrap()).unwrap();
    let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let ikat = j.cookie(COOKIE_OIDC).unwrap();
    let alur = Alur {
        state: q["state"].clone(),
        nonce: q["nonce"].clone(),
        tantangan: q["code_challenge"].clone(),
        ikat: ikat.clone(),
    };
    let kode = u
        .idp
        .kode(&alur, &subjek, &TokenOpsi::default(), u.sekarang());
    let hasil = u
        .callback(
            &serde_urlencoded::to_string([("code", kode.as_str()), ("state", alur.state.as_str())])
                .unwrap(),
            Some(&ikat),
        )
        .await;
    assert_eq!(hasil.lokasi(), "/keamanan?sso=sudah_tertaut");
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM admin_user_sso WHERE pengguna_id = $1")
        .bind(u.pengguna_id)
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert_eq!(n, 0);
    let diaudit: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_akses WHERE aksi = 'tautkan_sso' AND hasil = 'diizinkan' AND pengguna_id = $1")
        .bind(u.pengguna_id)
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert_eq!(
        diaudit, 0,
        "tidak ada baris audit untuk penautan yang gagal"
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn tautkan_tanpa_sso_aktif_dan_pengguna_yang_dinonaktifkan_di_tengah_jalan() {
    let mati = siapkan(Konfig {
        sso_aktif: false,
        ..Konfig::default()
    })
    .await;
    let cookie = mati.sesi_password().await;
    let j = mati
        .minta(
            Method::POST,
            TAUTKAN,
            Some(&cookie),
            Some(json!({ "password": PASSWORD })),
        )
        .await;
    assert_eq!(
        (j.status, j.json["errors"][0]["type"].as_str()),
        (StatusCode::CONFLICT, Some("sso_disabled"))
    );

    let u = siapkan(Konfig::default()).await;
    let cookie = u.sesi_password().await;
    let j = u
        .minta(
            Method::POST,
            TAUTKAN,
            Some(&cookie),
            Some(json!({ "password": PASSWORD })),
        )
        .await;
    let url = reqwest::Url::parse(j.json["url"].as_str().unwrap()).unwrap();
    let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let ikat = j.cookie(COOKIE_OIDC).unwrap();
    // The account is deactivated while the user is at the identity provider.
    sqlx::query("UPDATE admin_user SET aktif = false WHERE pengguna_id = $1")
        .bind(u.pengguna_id)
        .execute(&u.su)
        .await
        .unwrap();
    let alur = Alur {
        state: q["state"].clone(),
        nonce: q["nonce"].clone(),
        tantangan: q["code_challenge"].clone(),
        ikat: ikat.clone(),
    };
    let subjek = Uji::subjek();
    let kode = u
        .idp
        .kode(&alur, &subjek, &TokenOpsi::default(), u.sekarang());
    let hasil = u
        .callback(
            &serde_urlencoded::to_string([("code", kode.as_str()), ("state", alur.state.as_str())])
                .unwrap(),
            Some(&ikat),
        )
        .await;
    assert_eq!(hasil.lokasi(), "/keamanan?sso=gagal");
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM admin_user_sso WHERE pengguna_id = $1")
        .bind(u.pengguna_id)
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn melepas_tautan_butuh_kata_sandi_dan_diaudit() {
    let u = siapkan(Konfig::default()).await;
    let cookie = u.sesi_password().await;
    // Nothing to unlink.
    let j = u
        .minta(
            Method::POST,
            LEPAS,
            Some(&cookie),
            Some(json!({ "password": PASSWORD })),
        )
        .await;
    assert_eq!(
        (j.status, j.json["errors"][0]["type"].as_str()),
        (StatusCode::CONFLICT, Some("not_linked"))
    );

    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;
    let j = u
        .minta(
            Method::POST,
            LEPAS,
            None,
            Some(json!({ "password": PASSWORD })),
        )
        .await;
    assert_eq!(j.status, StatusCode::UNAUTHORIZED);
    let j = u
        .minta(
            Method::POST,
            LEPAS,
            Some(&cookie),
            Some(json!({ "password": "salah-sekali-bukan" })),
        )
        .await;
    assert_eq!(
        (j.status, j.json["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("reauthentication_failed"))
    );
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM admin_user_sso WHERE pengguna_id = $1")
        .bind(u.pengguna_id)
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert_eq!(n, 1, "kata sandi salah tidak melepas");

    let j = u
        .minta(
            Method::POST,
            LEPAS,
            Some(&cookie),
            Some(json!({ "password": PASSWORD })),
        )
        .await;
    assert_eq!(j.status, StatusCode::NO_CONTENT, "{}", j.json);
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM admin_user_sso WHERE pengguna_id = $1")
        .bind(u.pengguna_id)
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert_eq!(n, 0);
    let (jumlah, filter): (i64, String) = sqlx::query_as(
        "SELECT count(*) OVER (), filter_kueri::text FROM audit_akses \
         WHERE aksi = 'lepas_sso' AND target_pengguna_id = $1 AND pengguna_id = $1 AND hasil = 'diizinkan'",
    )
    .bind(u.pengguna_id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(jumlah, 1);
    assert!(!filter.contains(&subjek));
    // Gone: a second call is a state mismatch, and the identity no longer logs in.
    let j = u
        .minta(
            Method::POST,
            LEPAS,
            Some(&cookie),
            Some(json!({ "password": PASSWORD })),
        )
        .await;
    assert_eq!(j.status, StatusCode::CONFLICT);
    assert_eq!(
        u.masuk_sso(None, &subjek, &TokenOpsi::default())
            .await
            .lokasi(),
        "/login?sso=akun_tidak_terdaftar"
    );
}

/// Unlinking must not lock the user out: when the password cannot get the account back in, it is
/// refused.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn melepas_tautan_ditolak_bila_kata_sandi_dimatikan_untuk_akun_itu() {
    for (mode, peran, ditolak) in [
        (LoginPassword::Mati, "operator", true),
        (LoginPassword::PlatformAdmin, "operator", true),
        (LoginPassword::PlatformAdmin, "platform_admin", false),
    ] {
        // Log in with the password first (open policy), then tighten it as the operator would.
        let awal = siapkan(Konfig {
            peran: vec![peran],
            ..Konfig::default()
        })
        .await;
        let cookie = awal.sesi_password().await;
        let subjek = Uji::subjek();
        awal.tautan(awal.pengguna_id, &subjek).await;
        // A second app on the same database and session cookie, with the stricter flag.
        let ketat = siapkan(Konfig {
            peran: vec![peran],
            login_password: mode,
            ..Konfig::default()
        })
        .await;
        sqlx::query("UPDATE admin_session SET pengguna_id = $1 WHERE pengguna_id = $2")
            .bind(ketat.pengguna_id)
            .bind(awal.pengguna_id)
            .execute(&awal.su)
            .await
            .unwrap();
        ketat.tautan(ketat.pengguna_id, &Uji::subjek()).await;
        let j = ketat
            .minta(
                Method::POST,
                LEPAS,
                Some(&cookie),
                Some(json!({ "password": PASSWORD })),
            )
            .await;
        if ditolak {
            assert_eq!(
                (j.status, j.json["errors"][0]["type"].as_str()),
                (StatusCode::CONFLICT, Some("password_login_disabled")),
                "{mode:?}/{peran}"
            );
        } else {
            assert_eq!(
                j.status,
                StatusCode::NO_CONTENT,
                "{mode:?}/{peran}: {}",
                j.json
            );
        }
    }
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn kata_sandi_salah_berulang_pada_tautan_mandiri_dibatasi_seperti_login() {
    let u = siapkan(Konfig::default()).await;
    let cookie = u.sesi_password().await;
    let mut kode = Vec::new();
    for _ in 0..6 {
        let j = u
            .minta(
                Method::POST,
                TAUTKAN,
                Some(&cookie),
                Some(json!({ "password": "salah-sekali-bukan" })),
            )
            .await;
        kode.push(j.status.as_u16());
    }
    // The login cleared the bucket, so five wrong tries get a slot (403) and the sixth is refused.
    assert_eq!(kode, [403, 403, 403, 403, 403, 429], "{kode:?}");
}

// ============================================================================ nothing secret in the logs

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn code_state_nonce_verifier_token_dan_secret_tidak_muncul_di_log() {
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
    // Only our own crates: third-party internals are not ours to vouch for.
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new(
            "poolrouter_webserver=trace,poolrouter_core=trace",
        ))
        .with_ansi(false)
        .with_writer(penyangga.clone())
        .finish();
    let _penjaga = tracing::subscriber::set_default(subscriber);

    let u = siapkan(Konfig::default()).await;
    let subjek = Uji::subjek();
    u.tautan(u.pengguna_id, &subjek).await;
    let mut rahasia: Vec<String> = vec![
        CLIENT_SECRET.to_owned(),
        subjek.clone(),
        "RAHASIA-DESKRIPSI-IDP-jangan-dicatat".to_owned(),
        "AKSES-TOKEN-JANGAN-DICATAT".to_owned(),
    ];

    // A good login, and a pile of failures that each touch a different secret.
    let (_, alur) = u.mulai(Some("/clients"), None).await;
    let alur = alur.unwrap();
    let catatan: Value =
        serde_json::from_str(&u.catatan_redis(&alur.state).await.unwrap()).unwrap();
    rahasia.extend([
        alur.state.clone(),
        alur.nonce.clone(),
        alur.ikat.clone(),
        catatan["verifier"].as_str().unwrap().to_owned(),
    ]);
    let kode = u.idp.kode(
        &alur,
        &subjek,
        &TokenOpsi::default().dengan("nonce", json!("nonce-salah-yang-dicoba-penyerang")),
        u.sekarang(),
    );
    rahasia.push(kode.clone());
    let q = serde_urlencoded::to_string([("code", kode.as_str()), ("state", alur.state.as_str())])
        .unwrap();
    assert_eq!(
        u.callback(&q, Some(&alur.ikat)).await.lokasi(),
        "/login?sso=gagal"
    );
    assert_eq!(
        u.callback(&q, Some(&alur.ikat)).await.lokasi(),
        "/login?sso=gagal"
    );
    for status in [400, 503] {
        *u.idp.s.token_status.lock().unwrap() = Some(status);
        u.masuk_sso(None, &subjek, &TokenOpsi::default()).await;
    }
    *u.idp.s.token_status.lock().unwrap() = None;
    for error in ["access_denied", "server_error"] {
        let (_, a) = u.mulai(None, None).await;
        let a = a.unwrap();
        rahasia.push(a.state.clone());
        let q = serde_urlencoded::to_string([
            ("error", error),
            ("error_description", "RAHASIA-DESKRIPSI-IDP-jangan-dicatat"),
            ("state", a.state.as_str()),
        ])
        .unwrap();
        u.callback(&q, Some(&a.ikat)).await;
    }
    let (_, a) = u.mulai(None, None).await;
    let a = a.unwrap();
    let kode = u.idp.kode(&a, &subjek, &TokenOpsi::default(), u.sekarang());
    rahasia.push(kode.clone());
    let q = serde_urlencoded::to_string([("code", kode.as_str()), ("state", a.state.as_str())])
        .unwrap();
    let sukses = u.callback(&q, Some(&a.ikat)).await;
    assert_eq!(sukses.lokasi(), "/");
    rahasia.push(sukses.cookie(COOKIE_SESI).unwrap());
    // The ID token of the good login is a secret too: take it from the mock's last signing.
    let (_, a) = u.mulai(None, None).await;
    let a = a.unwrap();
    u.idp.kode(&a, &subjek, &TokenOpsi::default(), u.sekarang());
    let id_tokens: Vec<String> = u
        .idp
        .s
        .kode
        .lock()
        .unwrap()
        .values()
        .map(|c| c.id_token.clone())
        .collect();
    rahasia.extend(id_tokens);
    // Link mode and unlink touch the password path as well.
    let cookie = sesi_cookie(&sukses);
    u.minta(
        Method::POST,
        LEPAS,
        Some(&cookie),
        Some(json!({ "password": "salah-sekali-bukan" })),
    )
    .await;

    let log = String::from_utf8(penyangga.0.lock().unwrap().clone()).unwrap();
    assert!(!log.is_empty(), "uji ini harus benar-benar menangkap log");
    for r in rahasia.iter().filter(|r| !r.is_empty()) {
        assert!(!log.contains(r.as_str()), "log memuat rahasia: {r}");
    }
    assert!(!log.contains(PASSWORD));
}
