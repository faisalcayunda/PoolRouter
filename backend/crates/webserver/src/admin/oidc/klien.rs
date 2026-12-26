//! The identity provider client: discovery, JWKS, the code exchange and ID token verification.
//!
//! Everything here is lazy. The webserver starts, answers `/readyz` and serves the downstream API
//! whether or not the identity provider is reachable; the first call that needs it is the only
//! one that finds out, and the user then gets `/login?sso=tidak_tersedia`.
//!
//! - **Discovery** is cached for 1 h. If a refresh fails, the cached copy is served while it is
//!   younger than 24 h (stale-if-error). The document's `issuer` must equal the configured one,
//!   and its endpoints must be `https` (`http` only when the issuer itself is `http`, which the
//!   config allows in dev and ci).
//! - **JWKS** is cached in memory. The lifetime comes from `Cache-Control: max-age`, clamped to 5
//!   minutes .. 1 hour (5 minutes when absent). A token whose `kid` is not in the cache refetches
//!   the set, but at most once per 60 s, and concurrent misses share one fetch (single flight).
//! - **Failed fetches are remembered for 10 s** (discovery and JWKS each): while the identity provider is down, the
//!   requests that arrive meanwhile answer `TidakTersedia` at once (or serve the stale discovery copy) instead of each
//!   waiting its turn behind the 3 s timeout of the single flight. A cache hit never waits for it.
//! - **Timeouts**: 3 s for discovery and JWKS, 5 s for the token endpoint; no redirect is followed;
//!   response bodies are capped.
//! - All times come from the caller's injected clock, so tests move time instead of sleeping.
//!
//! Nothing here logs a response body, a URL query, a token, a code, a client secret or an error
//! description. Failures are logged as a closed `jenis` only: the text of a transport error can
//! carry the request URL.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Duration as Rentang, Utc};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use poolrouter_core::admin::oidc::{AlgIdToken, AturanKlaim};
use poolrouter_core::config::{MetodeAuthKlien, OidcConfig};
use reqwest::Url;
use secrecy::{ExposeSecret, SecretString};
use serde::Serialize;
use serde_json::{Map, Value};
use tokio::sync::{Mutex, RwLock};

use super::idtoken::{AlasanTolak, IdentitasSso, KonteksToken, verifikasi_klaim};
use super::negara::{Mode, NegaraOidc, acak_b64};

/// Largest discovery, JWKS or token response read.
const MAKS_BADAN: usize = 256 * 1024;
/// Largest ID token accepted.
const MAKS_ID_TOKEN: usize = 16 * 1024;
/// Most keys read from one JWKS.
const MAKS_KUNCI: usize = 32;

/// Cache lifetimes and timeouts. The defaults are the contract; tests build smaller ones.
#[derive(Debug, Clone, Copy)]
pub struct BatasCache {
    pub penemuan_segar: Rentang,
    pub penemuan_basi: Rentang,
    pub jwks_min: Rentang,
    pub jwks_maks: Rentang,
    /// Minimum time between two JWKS fetches caused by an unknown `kid`.
    pub jeda_refetch: Rentang,
    pub waktu_penemuan: Duration,
    pub waktu_token: Duration,
    /// How long a failed discovery or JWKS fetch is remembered, so an outage does not queue every request behind a timeout.
    pub cache_gagal: Rentang,
}

impl Default for BatasCache {
    fn default() -> Self {
        Self {
            penemuan_segar: Rentang::hours(1),
            penemuan_basi: Rentang::hours(24),
            jwks_min: Rentang::minutes(5),
            jwks_maks: Rentang::hours(1),
            jeda_refetch: Rentang::seconds(60),
            waktu_penemuan: Duration::from_secs(3),
            waktu_token: Duration::from_secs(5),
            cache_gagal: Rentang::seconds(10),
        }
    }
}

/// Why a call to the identity provider did not give a usable result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GalatIdp {
    /// Unreachable, timed out, answered with a server error, or answered nonsense: not the user's
    /// fault and worth retrying (`/login?sso=tidak_tersedia`).
    TidakTersedia,
    /// The token endpoint refused the code or the client (`4xx`).
    Ditolak,
    /// The ID token did not verify.
    TokenTidakValid(AlasanTolak),
}

#[derive(Clone)]
struct Penemuan {
    authorization_endpoint: Url,
    token_endpoint: Url,
    jwks_uri: Url,
}

struct PenemuanTersimpan {
    nilai: Penemuan,
    diambil_at: DateTime<Utc>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JenisKunci {
    Rsa,
    Ec,
}

struct KunciJwk {
    kid: Option<String>,
    jenis: JenisKunci,
    /// The key's own `alg`, when it declares one.
    alg: Option<String>,
    kunci: DecodingKey,
}

struct DaftarKunci {
    kunci: Vec<KunciJwk>,
    diambil_at: DateTime<Utc>,
    kedaluwarsa_at: DateTime<Utc>,
}

enum Cari {
    Ketemu(usize),
    Tidak,
    Ambigu,
}

impl DaftarKunci {
    /// The key for a token with header `kid` and `alg`. The key type must fit the algorithm and a
    /// key that declares another `alg` is skipped. Without a `kid` only an unambiguous single
    /// candidate is accepted.
    fn cari(&self, kid: Option<&str>, alg: AlgIdToken) -> Cari {
        let cocok = |k: &KunciJwk| {
            let jenis_ok = matches!(
                (alg, k.jenis),
                (AlgIdToken::Rs256, JenisKunci::Rsa) | (AlgIdToken::Es256, JenisKunci::Ec)
            );
            jenis_ok && k.alg.as_deref().is_none_or(|a| a == alg.as_str())
        };
        match kid {
            Some(kid) => self
                .kunci
                .iter()
                .position(|k| k.kid.as_deref() == Some(kid) && cocok(k))
                .map_or(Cari::Tidak, Cari::Ketemu),
            None => {
                let mut calon = self.kunci.iter().enumerate().filter(|(_, k)| cocok(k));
                match (calon.next(), calon.next()) {
                    (Some((i, _)), None) => Cari::Ketemu(i),
                    (None, _) => Cari::Tidak,
                    _ => Cari::Ambigu,
                }
            }
        }
    }
}

/// The client assertion key of `private_key_jwt`, parsed once at startup.
struct KunciAssertion {
    kunci: EncodingKey,
    alg: Algorithm,
    kid: Option<String>,
}

pub struct Layanan {
    issuer: String,
    client_id: String,
    metode: MetodeAuthKlien,
    client_secret: Option<SecretString>,
    assertion: Option<KunciAssertion>,
    scope: String,
    subject_claim: String,
    mfa_claim: Option<AturanKlaim>,
    algs: Vec<AlgIdToken>,
    redirect_uri: String,
    /// Plain `http://` endpoints are allowed only when the issuer itself is `http`.
    izinkan_http: bool,
    http: reqwest::Client,
    batas: BatasCache,
    pub(super) negara: NegaraOidc,
    penemuan: RwLock<Option<PenemuanTersimpan>>,
    kunci_penemuan: Mutex<()>,
    jwks: RwLock<Option<Arc<DaftarKunci>>>,
    kunci_jwks: Mutex<()>,
    /// When the last discovery / JWKS fetch failed (injected clock), for the negative cache.
    gagal_penemuan: std::sync::Mutex<Option<DateTime<Utc>>>,
    gagal_jwks: std::sync::Mutex<Option<DateTime<Utc>>>,
}

/// Claims of a client assertion (RFC 7523): the client is both issuer and subject.
#[derive(Serialize)]
struct KlaimAssertion<'a> {
    iss: &'a str,
    sub: &'a str,
    aud: &'a str,
    iat: i64,
    exp: i64,
    jti: String,
}

fn kunci_assertion(pem: &SecretString, kid: Option<&String>) -> Result<KunciAssertion, String> {
    let pem = pem.expose_secret().as_bytes();
    let (kunci, alg) = if let Ok(k) = EncodingKey::from_rsa_pem(pem) {
        (k, Algorithm::RS256)
    } else if let Ok(k) = EncodingKey::from_ec_pem(pem) {
        (k, Algorithm::ES256)
    } else {
        return Err("POOLROUTER_OIDC_CLIENT_KEY is not an RSA or P-256 private key".to_owned());
    };
    Ok(KunciAssertion {
        kunci,
        alg,
        kid: kid.cloned(),
    })
}

impl Layanan {
    /// Build the client from the validated config. No network call: only the HTTP client, the
    /// extra CA and the assertion key are prepared, and a bad one fails startup by variable name.
    pub fn baru(
        cfg: &OidcConfig,
        asal_ui: &str,
        redis: redis::Client,
        batas: BatasCache,
    ) -> Result<Self, String> {
        let mut http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(batas.waktu_penemuan)
            .user_agent("poolrouter-admin-oidc");
        if let Some(pem) = &cfg.ca_pem {
            let sertifikat = reqwest::Certificate::from_pem_bundle(pem.as_bytes())
                .ok()
                .filter(|daftar| !daftar.is_empty())
                .ok_or_else(|| {
                    "POOLROUTER_OIDC_CA_FILE holds no readable certificate".to_owned()
                })?;
            http = http.tls_certs_merge(sertifikat);
        }
        let http = http
            .build()
            .map_err(|_| "OIDC http client could not be built".to_owned())?;
        let assertion = match &cfg.client_key {
            Some(pem) => Some(kunci_assertion(pem, cfg.client_key_id.as_ref())?),
            None => None,
        };
        let secret = cfg
            .client_secret
            .as_ref()
            .map(|s| SecretString::from(s.expose_secret().to_owned()));
        Ok(Self {
            issuer: cfg.issuer.clone(),
            client_id: cfg.client_id.clone(),
            metode: cfg.metode_auth,
            client_secret: secret,
            assertion,
            scope: cfg.scope.clone(),
            subject_claim: cfg.subject_claim.clone(),
            mfa_claim: cfg.mfa_claim.clone(),
            algs: cfg.algs.clone(),
            redirect_uri: format!(
                "{}/admin/v1/auth/oidc/callback",
                asal_ui.trim_end_matches('/')
            ),
            izinkan_http: cfg.issuer.starts_with("http://"),
            http,
            batas,
            negara: NegaraOidc::baru(redis),
            penemuan: RwLock::new(None),
            kunci_penemuan: Mutex::new(()),
            jwks: RwLock::new(None),
            kunci_jwks: Mutex::new(()),
            gagal_penemuan: std::sync::Mutex::new(None),
            gagal_jwks: std::sync::Mutex::new(None),
        })
    }

    pub fn issuer(&self) -> &str {
        &self.issuer
    }

    // ------------------------------------------------------------------ HTTP

    /// One GET of a JSON document: bounded time, no redirect, bounded body, `2xx` only. Returns the
    /// value and the `max-age` of its `Cache-Control`, if any.
    async fn ambil_json(
        &self,
        url: &Url,
        batas_waktu: Duration,
    ) -> Result<(Value, Option<i64>), GalatIdp> {
        let respons = self
            .http
            .get(url.clone())
            .header(reqwest::header::ACCEPT, "application/json")
            .timeout(batas_waktu)
            .send()
            .await
            .map_err(|e| catat_transport(&e))?;
        if !respons.status().is_success() {
            tracing::warn!(
                jenis = "status_tidak_ok",
                status = respons.status().as_u16(),
                "admin: OIDC: dokumen IdP tidak diambil"
            );
            return Err(GalatIdp::TidakTersedia);
        }
        let umur = respons
            .headers()
            .get(reqwest::header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok())
            .and_then(max_age);
        let badan = baca_terbatas(respons).await?;
        let nilai = serde_json::from_slice(&badan).map_err(|_| {
            tracing::warn!(jenis = "bukan_json", "admin: OIDC: dokumen IdP rusak");
            GalatIdp::TidakTersedia
        })?;
        Ok((nilai, umur))
    }

    // ------------------------------------------------------------------ discovery

    async fn muat_penemuan(&self) -> Result<Penemuan, GalatIdp> {
        let alamat = format!(
            "{}/.well-known/openid-configuration",
            self.issuer.trim_end_matches('/')
        );
        let url = Url::parse(&alamat).map_err(|_| GalatIdp::TidakTersedia)?;
        let (nilai, _) = self.ambil_json(&url, self.batas.waktu_penemuan).await?;
        let Some(dok) = nilai.as_object() else {
            return Err(GalatIdp::TidakTersedia);
        };
        if dok.get("issuer").and_then(Value::as_str) != Some(self.issuer.as_str()) {
            tracing::warn!(
                jenis = "issuer_tidak_cocok",
                "admin: OIDC: discovery ditolak"
            );
            return Err(GalatIdp::TidakTersedia);
        }
        let titik = |nama: &str| -> Result<Url, GalatIdp> {
            let u = dok
                .get(nama)
                .and_then(Value::as_str)
                .and_then(|t| Url::parse(t).ok())
                .filter(|u| {
                    u.host_str().is_some()
                        && (u.scheme() == "https" || (self.izinkan_http && u.scheme() == "http"))
                });
            u.ok_or_else(|| {
                tracing::warn!(
                    jenis = "endpoint_tidak_valid",
                    "admin: OIDC: discovery ditolak"
                );
                GalatIdp::TidakTersedia
            })
        };
        Ok(Penemuan {
            authorization_endpoint: titik("authorization_endpoint")?,
            token_endpoint: titik("token_endpoint")?,
            jwks_uri: titik("jwks_uri")?,
        })
    }

    /// The discovery document: from cache while fresh, refetched (single flight) when not, and the
    /// stale copy when the refetch fails and it is younger than the stale limit.
    async fn penemuan(&self, sekarang: DateTime<Utc>) -> Result<Penemuan, GalatIdp> {
        let segar = |t: &PenemuanTersimpan| sekarang - t.diambil_at < self.batas.penemuan_segar;
        if let Some(t) = self.penemuan.read().await.as_ref().filter(|t| segar(t)) {
            return Ok(t.nilai.clone());
        }
        let _satu_penarik = self.kunci_penemuan.lock().await;
        if let Some(t) = self.penemuan.read().await.as_ref().filter(|t| segar(t)) {
            return Ok(t.nilai.clone());
        }
        // Requests queue on the lock above, so this is where the last failure is looked at: the one that won the lock
        // before them already paid the timeout. They answer from the stale copy, or `TidakTersedia`, without a fetch.
        let dicoba = !self.baru_gagal(&self.gagal_penemuan, sekarang);
        let hasil = if dicoba {
            self.muat_penemuan().await
        } else {
            Err(GalatIdp::TidakTersedia)
        };
        match hasil {
            Ok(nilai) => {
                *self.penemuan.write().await = Some(PenemuanTersimpan {
                    nilai: nilai.clone(),
                    diambil_at: sekarang,
                });
                Ok(nilai)
            }
            Err(e) => {
                // Only a fetch that was really made starts the window: answering from the marker must not extend it, or
                // steady traffic would keep an outage "remembered" long after the provider is back.
                if dicoba {
                    self.catat_gagal(&self.gagal_penemuan, sekarang);
                }
                let basi = self.penemuan.read().await;
                match basi
                    .as_ref()
                    .filter(|t| sekarang - t.diambil_at < self.batas.penemuan_basi)
                {
                    Some(t) => {
                        tracing::warn!(
                            jenis = "discovery_basi_dipakai",
                            "admin: OIDC: IdP tidak terjangkau, discovery lama dipakai"
                        );
                        Ok(t.nilai.clone())
                    }
                    None => Err(e),
                }
            }
        }
    }

    /// Did the fetch recorded in `tempat` fail less than `cache_gagal` ago (on the injected clock)?
    fn baru_gagal(
        &self,
        tempat: &std::sync::Mutex<Option<DateTime<Utc>>>,
        sekarang: DateTime<Utc>,
    ) -> bool {
        tempat
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some_and(|t| sekarang - t < self.batas.cache_gagal)
    }

    /// Remember a failed fetch. Only `TidakTersedia` failures come through here: a transport error, a non-2xx answer, a
    /// malformed or empty document. A token that does not verify is not a fetch failure and never lands here.
    fn catat_gagal(
        &self,
        tempat: &std::sync::Mutex<Option<DateTime<Utc>>>,
        sekarang: DateTime<Utc>,
    ) {
        *tempat
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(sekarang);
    }

    /// The authorization URL for one started login: code flow, PKCE S256, the stored nonce and
    /// state. `state` and `tantangan` come from the caller's fresh random values.
    pub async fn url_otorisasi(
        &self,
        state: &str,
        nonce: &str,
        tantangan: &str,
        mode: Mode,
        sekarang: DateTime<Utc>,
    ) -> Result<String, GalatIdp> {
        let p = self.penemuan(sekarang).await?;
        Ok(self.susun_url(p.authorization_endpoint, state, nonce, tantangan, mode))
    }

    fn susun_url(
        &self,
        mut url: Url,
        state: &str,
        nonce: &str,
        tantangan: &str,
        mode: Mode,
    ) -> String {
        let mut q = url.query_pairs_mut();
        q.append_pair("response_type", "code")
            .append_pair("client_id", &self.client_id)
            .append_pair("redirect_uri", &self.redirect_uri)
            .append_pair("scope", &self.scope)
            .append_pair("state", state)
            .append_pair("nonce", nonce)
            .append_pair("code_challenge", tantangan)
            .append_pair("code_challenge_method", "S256");
        // Linking proves who holds the identity: the provider must authenticate the user again,
        // not reuse whatever session the browser already has there. Login mode leaves it to the
        // provider (SSO).
        if mode == Mode::Tautkan {
            q.append_pair("prompt", "login");
        }
        drop(q);
        url.into()
    }

    // ------------------------------------------------------------------ token endpoint

    /// Client authentication fields (form or header), by the configured method.
    fn auth_klien(
        &self,
        form: &mut Vec<(&'static str, String)>,
        token_endpoint: &Url,
        sekarang: DateTime<Utc>,
    ) -> Result<Option<(String, String)>, GalatIdp> {
        match self.metode {
            MetodeAuthKlien::SecretPost => {
                let secret = self.client_secret.as_ref().ok_or(GalatIdp::TidakTersedia)?;
                form.push(("client_id", self.client_id.clone()));
                form.push(("client_secret", secret.expose_secret().to_owned()));
                Ok(None)
            }
            MetodeAuthKlien::SecretBasic => {
                // RFC 6749 section 2.3.1: both parts are form-urlencoded before the Basic encoding.
                let secret = self.client_secret.as_ref().ok_or(GalatIdp::TidakTersedia)?;
                Ok(Some((
                    form_encode(&self.client_id),
                    form_encode(secret.expose_secret()),
                )))
            }
            MetodeAuthKlien::PrivateKeyJwt => {
                let k = self.assertion.as_ref().ok_or(GalatIdp::TidakTersedia)?;
                let sekarang_detik = sekarang.timestamp();
                let klaim = KlaimAssertion {
                    iss: &self.client_id,
                    sub: &self.client_id,
                    aud: token_endpoint.as_str(),
                    iat: sekarang_detik,
                    exp: sekarang_detik + 60,
                    jti: acak_b64().map_err(|_| GalatIdp::TidakTersedia)?,
                };
                let mut header = Header::new(k.alg);
                header.kid.clone_from(&k.kid);
                let jwt = jsonwebtoken::encode(&header, &klaim, &k.kunci).map_err(|_| {
                    tracing::error!(
                        jenis = "assertion_gagal",
                        "admin: OIDC: client assertion tidak bisa ditandatangani"
                    );
                    GalatIdp::TidakTersedia
                })?;
                form.push(("client_id", self.client_id.clone()));
                form.push((
                    "client_assertion_type",
                    "urn:ietf:params:oauth:client-assertion-type:jwt-bearer".to_owned(),
                ));
                form.push(("client_assertion", jwt));
                Ok(None)
            }
        }
    }

    /// Exchange the authorization code for the ID token string. The access token and everything else
    /// in the answer are ignored (no introspection, no userinfo).
    pub async fn tukar_kode(
        &self,
        kode: &str,
        verifier: &str,
        sekarang: DateTime<Utc>,
    ) -> Result<String, GalatIdp> {
        let p = self.penemuan(sekarang).await?;
        let mut form: Vec<(&'static str, String)> = vec![
            ("grant_type", "authorization_code".to_owned()),
            ("code", kode.to_owned()),
            ("redirect_uri", self.redirect_uri.clone()),
            ("code_verifier", verifier.to_owned()),
        ];
        let basic = self.auth_klien(&mut form, &p.token_endpoint, sekarang)?;
        let badan = serde_urlencoded::to_string(&form).map_err(|_| GalatIdp::TidakTersedia)?;
        let mut req = self
            .http
            .post(p.token_endpoint.clone())
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .header(reqwest::header::ACCEPT, "application/json")
            .timeout(self.batas.waktu_token)
            .body(badan);
        if let Some((id, secret)) = basic {
            req = req.basic_auth(id, Some(secret));
        }
        let respons = req.send().await.map_err(|e| catat_transport(&e))?;
        let status = respons.status();
        if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            tracing::warn!(
                jenis = "token_server_error",
                status = status.as_u16(),
                "admin: OIDC: token endpoint gagal"
            );
            return Err(GalatIdp::TidakTersedia);
        }
        if !status.is_success() {
            // The body of a refusal can carry `error_description`; it is never read.
            tracing::warn!(
                jenis = "token_ditolak",
                status = status.as_u16(),
                "admin: OIDC: token endpoint menolak"
            );
            return Err(GalatIdp::Ditolak);
        }
        let badan = baca_terbatas(respons).await?;
        let nilai: Value = serde_json::from_slice(&badan).map_err(|_| {
            tracing::warn!(
                jenis = "token_bukan_json",
                "admin: OIDC: jawaban token rusak"
            );
            GalatIdp::TidakTersedia
        })?;
        match nilai.get("id_token").and_then(Value::as_str) {
            Some(t) if !t.is_empty() => Ok(t.to_owned()),
            _ => {
                tracing::warn!(
                    jenis = "id_token_hilang",
                    "admin: OIDC: jawaban token tanpa id_token"
                );
                Err(GalatIdp::Ditolak)
            }
        }
    }

    // ------------------------------------------------------------------ JWKS

    async fn muat_jwks(&self, sekarang: DateTime<Utc>) -> Result<DaftarKunci, GalatIdp> {
        let p = self.penemuan(sekarang).await?;
        let (nilai, umur) = self
            .ambil_json(&p.jwks_uri, self.batas.waktu_penemuan)
            .await?;
        let (min, maks) = (
            self.batas.jwks_min.num_seconds(),
            self.batas.jwks_maks.num_seconds(),
        );
        let ttl = Rentang::seconds(umur.unwrap_or(min).clamp(min, maks));
        let kunci = urai_jwks(&nilai);
        if kunci.is_empty() {
            tracing::warn!(
                jenis = "jwks_kosong",
                "admin: OIDC: JWKS tanpa kunci yang bisa dipakai"
            );
            return Err(GalatIdp::TidakTersedia);
        }
        Ok(DaftarKunci {
            kunci,
            diambil_at: sekarang,
            kedaluwarsa_at: sekarang + ttl,
        })
    }

    /// The key for a token. A cache hit costs nothing. A miss refetches only after the cooldown,
    /// and concurrent misses share one fetch: once the lock is won, a set fetched meanwhile is used
    /// as it is.
    async fn kunci_untuk(
        &self,
        kid: Option<&str>,
        alg: AlgIdToken,
        sekarang: DateTime<Utc>,
    ) -> Result<(Arc<DaftarKunci>, usize), GalatIdp> {
        let salah = GalatIdp::TokenTidakValid(AlasanTolak::TandaTanganSalah);
        let mut dilihat = None;
        if let Some(d) = self.jwks.read().await.as_ref() {
            if d.kedaluwarsa_at > sekarang {
                match d.cari(kid, alg) {
                    Cari::Ketemu(i) => return Ok((d.clone(), i)),
                    Cari::Ambigu => return Err(salah),
                    Cari::Tidak => {}
                }
                if sekarang - d.diambil_at < self.batas.jeda_refetch {
                    return Err(salah);
                }
            }
            dilihat = Some(d.diambil_at);
        }
        let _satu_penarik = self.kunci_jwks.lock().await;
        if let Some(d) = self.jwks.read().await.as_ref()
            && Some(d.diambil_at) != dilihat
            && d.kedaluwarsa_at > sekarang
        {
            return match d.cari(kid, alg) {
                Cari::Ketemu(i) => Ok((d.clone(), i)),
                _ => Err(salah),
            };
        }
        // Callers queue on the lock above: after one fetch failed, the rest do not each wait out their own timeout.
        if self.baru_gagal(&self.gagal_jwks, sekarang) {
            return Err(GalatIdp::TidakTersedia);
        }
        let baru = match self.muat_jwks(sekarang).await {
            Ok(d) => Arc::new(d),
            Err(e) => {
                self.catat_gagal(&self.gagal_jwks, sekarang);
                return Err(e);
            }
        };
        *self.jwks.write().await = Some(baru.clone());
        match baru.cari(kid, alg) {
            Cari::Ketemu(i) => Ok((baru, i)),
            _ => Err(salah),
        }
    }

    // ------------------------------------------------------------------ ID token

    /// Verify an ID token: size, algorithm allow-list, key by `kid`, signature, then the claim
    /// checks of [`verifikasi_klaim`] against this login's nonce.
    pub async fn verifikasi_id_token(
        &self,
        token: &str,
        nonce: &str,
        sekarang: DateTime<Utc>,
    ) -> Result<IdentitasSso, GalatIdp> {
        let tolak = |a: AlasanTolak| GalatIdp::TokenTidakValid(a);
        if token.len() > MAKS_ID_TOKEN {
            return Err(tolak(AlasanTolak::FormatRusak));
        }
        let header =
            jsonwebtoken::decode_header(token).map_err(|_| tolak(AlasanTolak::FormatRusak))?;
        let (alg, jenis) = match header.alg {
            Algorithm::RS256 => (Algorithm::RS256, AlgIdToken::Rs256),
            Algorithm::ES256 => (Algorithm::ES256, AlgIdToken::Es256),
            _ => return Err(tolak(AlasanTolak::AlgTidakDiizinkan)),
        };
        if !self.algs.contains(&jenis) {
            return Err(tolak(AlasanTolak::AlgTidakDiizinkan));
        }
        let (daftar, i) = self
            .kunci_untuk(header.kid.as_deref(), jenis, sekarang)
            .await?;

        // Only the signature is checked here; the claims are checked below against the injected
        // clock, so every library check that reads the wall clock or a spec claim is off.
        let mut validasi = Validation::new(alg);
        validasi.required_spec_claims.clear();
        validasi.validate_exp = false;
        validasi.validate_nbf = false;
        validasi.validate_aud = false;
        let klaim =
            jsonwebtoken::decode::<Map<String, Value>>(token, &daftar.kunci[i].kunci, &validasi)
                .map_err(|_| tolak(AlasanTolak::TandaTanganSalah))?
                .claims;
        verifikasi_klaim(
            &klaim,
            &KonteksToken {
                issuer: &self.issuer,
                client_id: &self.client_id,
                nonce,
                subject_claim: &self.subject_claim,
                mfa_claim: self.mfa_claim.as_ref(),
                sekarang,
            },
        )
        .map_err(tolak)
    }
}

/// Log a transport failure by its class only (its text can include the URL).
fn catat_transport(e: &reqwest::Error) -> GalatIdp {
    let jenis = if e.is_timeout() {
        "timeout"
    } else if e.is_connect() {
        "koneksi"
    } else {
        "transport"
    };
    tracing::warn!(jenis, "admin: OIDC: IdP tidak terjangkau");
    GalatIdp::TidakTersedia
}

/// Read a body without ever holding more than [`MAKS_BADAN`] bytes.
async fn baca_terbatas(mut respons: reqwest::Response) -> Result<Vec<u8>, GalatIdp> {
    if respons
        .content_length()
        .is_some_and(|n| n as usize > MAKS_BADAN)
    {
        return Err(GalatIdp::TidakTersedia);
    }
    let mut badan = Vec::new();
    loop {
        match respons.chunk().await {
            Ok(Some(potong)) => {
                if badan.len() + potong.len() > MAKS_BADAN {
                    tracing::warn!(
                        jenis = "badan_terlalu_besar",
                        "admin: OIDC: jawaban IdP terlalu besar"
                    );
                    return Err(GalatIdp::TidakTersedia);
                }
                badan.extend_from_slice(&potong);
            }
            Ok(None) => return Ok(badan),
            Err(e) => return Err(catat_transport(&e)),
        }
    }
}

/// `max-age` of a `Cache-Control` value, in seconds. `no-store` and `no-cache` count as 0 (the
/// minimum lifetime then applies).
fn max_age(nilai: &str) -> Option<i64> {
    let mut umur = None;
    for arahan in nilai.split(',').map(|a| a.trim().to_ascii_lowercase()) {
        if arahan == "no-store" || arahan == "no-cache" {
            return Some(0);
        }
        if let Some(n) = arahan.strip_prefix("max-age=") {
            umur = n.trim_matches('"').parse::<i64>().ok().filter(|n| *n >= 0);
        }
    }
    umur
}

/// Form-urlencoding of one value (RFC 6749 appendix B).
fn form_encode(nilai: &str) -> String {
    serde_urlencoded::to_string([("v", nilai)])
        .unwrap_or_default()
        .trim_start_matches("v=")
        .to_owned()
}

/// The usable signature keys of a JWKS document: RSA and P-256 keys not marked for encryption. A
/// key that does not parse is skipped, not fatal, so one odd key cannot take SSO down.
fn urai_jwks(dok: &Value) -> Vec<KunciJwk> {
    let Some(daftar) = dok.get("keys").and_then(Value::as_array) else {
        return Vec::new();
    };
    daftar
        .iter()
        .take(MAKS_KUNCI)
        .filter_map(|k| {
            if k.get("use").is_some_and(|u| u.as_str() != Some("sig")) {
                return None;
            }
            let teks = |nama: &str| k.get(nama).and_then(Value::as_str);
            let (jenis, kunci) = match teks("kty")? {
                "RSA" => (
                    JenisKunci::Rsa,
                    DecodingKey::from_rsa_components(teks("n")?, teks("e")?).ok()?,
                ),
                "EC" if teks("crv") == Some("P-256") => (
                    JenisKunci::Ec,
                    DecodingKey::from_ec_components(teks("x")?, teks("y")?).ok()?,
                ),
                _ => return None,
            };
            Some(KunciJwk {
                kid: teks("kid").map(str::to_owned),
                jenis,
                alg: teks("alg").map(str::to_owned),
                kunci,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_age_reads_the_directive_and_treats_no_store_as_zero() {
        assert_eq!(max_age("public, max-age=3600"), Some(3600));
        assert_eq!(max_age("max-age=0"), Some(0));
        assert_eq!(max_age("no-store"), Some(0));
        assert_eq!(max_age("no-cache, max-age=600"), Some(0));
        assert_eq!(max_age("private"), None);
        assert_eq!(max_age("max-age=abc"), None);
        assert_eq!(max_age("MAX-AGE=120"), Some(120));
    }

    fn layanan_uji() -> Layanan {
        let cfg = OidcConfig {
            issuer: "https://idp.example.test/realm".to_owned(),
            client_id: "poolrouter-admin".to_owned(),
            metode_auth: MetodeAuthKlien::SecretPost,
            client_secret: Some(SecretString::from("secret-uji".to_owned())),
            client_key: None,
            client_key_id: None,
            scope: "openid".to_owned(),
            subject_claim: "sub".to_owned(),
            mfa_claim: None,
            algs: vec![AlgIdToken::Rs256],
            ca_pem: None,
        };
        Layanan::baru(
            &cfg,
            "https://ui.example.test",
            redis::Client::open("redis://127.0.0.1:1").expect("redis url"),
            BatasCache::default(),
        )
        .expect("layanan")
    }

    #[test]
    fn link_mode_forces_a_fresh_login_at_the_idp_and_login_mode_does_not() {
        let l = layanan_uji();
        let endpoint = Url::parse("https://idp.example.test/realm/authorize").unwrap();
        let tautkan =
            Url::parse(&l.susun_url(endpoint.clone(), "st", "no", "tan", Mode::Tautkan)).unwrap();
        let masuk = Url::parse(&l.susun_url(endpoint, "st", "no", "tan", Mode::Login)).unwrap();
        let prompt = |u: &Url| -> Vec<String> {
            u.query_pairs()
                .filter(|(k, _)| k == "prompt")
                .map(|(_, v)| v.into_owned())
                .collect()
        };
        assert_eq!(prompt(&tautkan), ["login"]);
        assert!(prompt(&masuk).is_empty());
        // Everything else is the same in both modes.
        for k in [
            "response_type",
            "client_id",
            "redirect_uri",
            "scope",
            "state",
            "nonce",
            "code_challenge",
            "code_challenge_method",
        ] {
            let ambil = |u: &Url| {
                u.query_pairs()
                    .find(|(n, _)| n == k)
                    .map(|(_, v)| v.into_owned())
            };
            assert!(ambil(&tautkan).is_some(), "{k}");
            assert_eq!(ambil(&tautkan), ambil(&masuk), "{k}");
        }
    }

    #[test]
    fn form_encoding_escapes_what_basic_auth_needs_escaped() {
        assert_eq!(form_encode("a b:c/d+e"), "a+b%3Ac%2Fd%2Be");
    }

    /// A PKCS#8 private key as PEM; the label is split so a secret scanner does not read this source
    /// as a committed key.
    fn pem_pkcs8(der: &[u8]) -> String {
        use base64::Engine as _;
        let b64 = base64::engine::general_purpose::STANDARD.encode(der);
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

    #[test]
    fn the_client_assertion_key_is_rsa_or_p256_and_nothing_else() {
        use aws_lc_rs::encoding::AsDer;
        use aws_lc_rs::rand::SystemRandom;
        use aws_lc_rs::rsa::{KeyPair as RsaKeyPair, KeySize};
        use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};

        let rsa = RsaKeyPair::generate(KeySize::Rsa2048).unwrap();
        let der = AsDer::<aws_lc_rs::encoding::Pkcs8V1Der>::as_der(&rsa).unwrap();
        let pem = SecretString::from(pem_pkcs8(der.as_ref()));
        let k = kunci_assertion(&pem, Some(&"kid-rsa".to_owned())).expect("RSA key");
        assert_eq!(
            (k.alg, k.kid.as_deref()),
            (Algorithm::RS256, Some("kid-rsa"))
        );
        // The assertion it signs is a three part JWT with the algorithm and `kid` in its header.
        let jwt = jsonwebtoken::encode(
            &{
                let mut h = Header::new(k.alg);
                h.kid.clone_from(&k.kid);
                h
            },
            &serde_json::json!({ "iss": "c" }),
            &k.kunci,
        )
        .expect("RSA assertion signs");
        assert_eq!(jwt.split('.').count(), 3);

        let ec =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
                .unwrap();
        let pem = SecretString::from(pem_pkcs8(ec.as_ref()));
        assert_eq!(
            kunci_assertion(&pem, None).expect("P-256 key").alg,
            Algorithm::ES256
        );

        let salah = SecretString::from("bukan-kunci-rahasia-xyz".to_owned());
        let e = kunci_assertion(&salah, None)
            .err()
            .expect("garbage refused");
        assert!(e.contains("POOLROUTER_OIDC_CLIENT_KEY") && !e.contains("rahasia-xyz"));
    }

    #[test]
    fn jwks_keeps_signature_keys_and_skips_the_rest() {
        let dok = serde_json::json!({ "keys": [
            { "kty": "RSA", "kid": "a", "n": "AQAB", "e": "AQAB" },
            { "kty": "RSA", "kid": "enc", "use": "enc", "n": "AQAB", "e": "AQAB" },
            { "kty": "oct", "kid": "h", "k": "c2VjcmV0" },
            { "kty": "EC", "kid": "p384", "crv": "P-384", "x": "AA", "y": "AA" },
            { "kty": "EC", "kid": "p256", "crv": "P-256", "x": "AA", "y": "AA" },
            "not-an-object"
        ]});
        let kunci = urai_jwks(&dok);
        let kid: Vec<_> = kunci.iter().filter_map(|k| k.kid.as_deref()).collect();
        assert_eq!(kid, ["a", "p256"]);
    }
}
