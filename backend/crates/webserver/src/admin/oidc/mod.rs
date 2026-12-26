//! SSO login for the admin UI: OpenID Connect authorization code with PKCE, backend for frontend
//! (ADR-0011). The browser only ever carries a short opaque `state` and a binding cookie; the
//! code exchange, the ID token and the nonce stay on the server.
//!
//! Four operations:
//! - `GET  /auth/oidc/mulai?kembali=` starts a login: a plain navigation (a form POST would be
//!   blocked by the CSP `form-action 'self'`), answered with a redirect to the identity provider.
//! - `GET  /auth/oidc/callback` finishes it. A GET, because a `Lax` cookie is not sent on a
//!   cross-site POST. Every outcome is a redirect to the UI with a closed `?sso=` reason or
//!   `?langkah=mfa`; no body, no token and no identity provider text ever reaches the browser.
//! - `POST /auth/me/sso/tautkan` (password re-entry) answers with the identity provider URL of a
//!   login in `tautkan` mode, bound to the caller; the callback then links the identity instead
//!   of logging in. The link flow cannot be started without that POST: there is no mode in the
//!   start URL.
//! - `POST /auth/me/sso/lepas` (password re-entry) removes the link.
//!
//! Invariants:
//! - **Single use, bound to the browser.** The state record is consumed in one Redis call, and the
//!   callback must present the `__Host-pr_oidc` cookie whose hash the record stores (constant
//!   time). The cookie is reused across tabs; the verifier is never in a cookie.
//! - **Fail closed, say little.** An unknown subject is `akun_tidak_terdaftar`, an inactive
//!   account is the same, and no `error_description`, code, state, nonce, verifier, token or
//!   secret is logged or returned. Logs carry closed reasons only.
//! - **Roles stay in the database.** The identity provider only proves who the person is.
//! - **No open redirect.** `kembali` is a same-origin path or the request is refused.
//! - **A local code step still applies** to an account with TOTP unless the ID token proves a
//!   second factor under `POOLROUTER_OIDC_MFA_CLAIM`.

mod idtoken;
mod klien;
mod negara;

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use poolrouter_core::admin::TokenSesi;
use poolrouter_core::admin::pra_sesi::JenisPraSesi;
use poolrouter_core::admin::sso::{self, HasilTautan, PelakuMandiri};
use poolrouter_core::audit::{Aksi, HasilLogin, MetodeLogin, Peran};
use serde::Deserialize;
use uuid::Uuid;

use super::batas_ip::Putusan;
use super::gerbang::JsonGerbang;
use super::login::{
    audit_metode, catat_login_berhasil, cookie_pra_sesi, cookie_sesi, password_diizinkan,
    perlu_langkah_kode, sumber_ip, user_agent,
};
use super::mfa_mandiri::{awal, bersihkan, cadangkan, password_cocok, reautentikasi_gagal};
use super::sesi::{AdminState, Galat};
use crate::api::admin::{SsoMandiriRequest, SsoTautkanUrl};
use crate::api::problem::{ProblemKodeAdmin, ValidasiErrorAdmin};

pub use klien::{BatasCache, GalatIdp, Layanan};
pub use negara::Mode;
use negara::{Ambil, Catatan, acak_b64, hash_hex, tantangan_s256};

/// The binding cookie of a started login (`Lax`, so the cross-site return from the identity
/// provider carries it; `HttpOnly`, `Secure`, `__Host-`).
pub const COOKIE_OIDC: &str = "__Host-pr_oidc";
/// Where link mode returns, and where the callback reports a link result.
const HALAMAN_KEAMANAN: &str = "/keamanan";
/// Longest `kembali` accepted.
const PANJANG_MAKS_KEMBALI: usize = 512;
/// Longest query string the callback reads; a real one is a few hundred bytes.
const PANJANG_MAKS_QUERY: usize = 4096;

/// The closed set of reasons the UI is told (`/login?sso=<kode>`, or `/keamanan?sso=<kode>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sebab {
    TidakTersedia,
    DitolakIdp,
    AkunTidakTerdaftar,
    Kedaluwarsa,
    Gagal,
    /// Link mode only: the identity is linked to an account already.
    SudahTertaut,
    /// Link mode only: the link was made.
    Tertaut,
}

impl Sebab {
    const fn kode(self) -> &'static str {
        match self {
            Self::TidakTersedia => "tidak_tersedia",
            Self::DitolakIdp => "ditolak_idp",
            Self::AkunTidakTerdaftar => "akun_tidak_terdaftar",
            Self::Kedaluwarsa => "kedaluwarsa",
            Self::Gagal => "gagal",
            Self::SudahTertaut => "sudah_tertaut",
            Self::Tertaut => "tertaut",
        }
    }
}

/// Where a reason is shown: the login screen, or the account page for link mode.
fn tujuan(mode: Mode, sebab: Sebab) -> String {
    match mode {
        Mode::Login => format!("/login?sso={}", sebab.kode()),
        Mode::Tautkan => format!("{HALAMAN_KEAMANAN}?sso={}", sebab.kode()),
    }
}

/// An `error` the identity provider put on the callback, mapped to the closed set. The text of
/// the error (and its description) is never kept.
fn sebab_dari_error(kode: &str) -> Sebab {
    match kode {
        "access_denied"
        | "login_required"
        | "consent_required"
        | "interaction_required"
        | "account_selection_required" => Sebab::DitolakIdp,
        "temporarily_unavailable" | "server_error" => Sebab::TidakTersedia,
        _ => Sebab::Gagal,
    }
}

/// Is `kembali` a same-origin path the redirect may use? It must start with a single `/`; a second
/// `/` or a `\` after it makes a protocol-relative URL, a backslash is read as a slash by
/// browsers, and control characters (tab, CR and LF are stripped by URL parsers, turning
/// `/<tab>/host` into `//host`) and anything outside printable ASCII are refused outright. No
/// scheme can appear because the first character is `/`.
pub fn kembali_sah(kembali: &str) -> bool {
    kembali.len() <= PANJANG_MAKS_KEMBALI
        && kembali.starts_with('/')
        && !kembali.starts_with("//")
        && !kembali.starts_with("/\\")
        && !kembali.contains('\\')
        && kembali.bytes().all(|b| b.is_ascii_graphic())
}

fn galat_kembali() -> Galat {
    Galat::validasi(vec![ValidasiErrorAdmin::dari_kode(
        "kembali", "format", None,
    )])
}

/// A 302 with the given cookies. `Cache-Control: no-store` comes from the router layer.
fn alihkan(lokasi: &str, cookies: Vec<HeaderValue>) -> Response {
    let mut res = StatusCode::FOUND.into_response();
    let lokasi = HeaderValue::from_str(lokasi)
        .unwrap_or_else(|_| HeaderValue::from_static("/login?sso=gagal"));
    res.headers_mut().insert(header::LOCATION, lokasi);
    for c in cookies {
        res.headers_mut().append(header::SET_COOKIE, c);
    }
    res
}

/// The binding cookie value, if the request has a well formed one (43 base64url characters).
fn ikat_dari_cookie(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|p| p.trim().split_once('='))
        .find(|(nama, _)| *nama == COOKIE_OIDC)
        .map(|(_, nilai)| nilai.trim().to_owned())
        .filter(|n| bentuk_acak(n))
}

/// A value from [`acak_b64`]: 43 characters of the base64url alphabet.
fn bentuk_acak(nilai: &str) -> bool {
    nilai.len() == 43
        && nilai
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn cookie_ikat(nilai: &str) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{COOKIE_OIDC}={nilai}; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age={}",
        negara::TTL_DETIK
    ))
    .expect("base64url selalu ASCII")
}

fn sama_waktu_tetap(a: &str, b: &str) -> bool {
    aws_lc_rs::constant_time::verify_slices_are_equal(a.as_bytes(), b.as_bytes()).is_ok()
}

/// Why starting a login failed. Both are "try later" for the user.
enum MulaiGagal {
    TidakTersedia,
}

/// Start one login: fresh state, nonce, verifier and (reused) binding, the record in Redis, and
/// the identity provider URL with the binding cookie to set. In link mode the record carries the
/// caller, so the callback links instead of logging in.
async fn mulai_alur(
    s: &AdminState,
    oidc: &Layanan,
    headers: &HeaderMap,
    mode: Mode,
    kembali: String,
    penautan: Option<(Uuid, Uuid, Peran)>,
) -> Result<(String, HeaderValue), MulaiGagal> {
    let sekarang = (s.jam)();
    let acak = || acak_b64().map_err(|_| MulaiGagal::TidakTersedia);
    let (state, nonce, verifier) = (acak()?, acak()?, acak()?);
    let ikat = match ikat_dari_cookie(headers) {
        Some(ada) => ada,
        None => acak()?,
    };
    let (pengguna_id, sesi_id, peran) = match penautan {
        Some((p, sesi, peran)) => (Some(p), Some(sesi), Some(peran.as_str().to_owned())),
        None => (None, None, None),
    };
    let url = oidc
        .url_otorisasi(&state, &nonce, &tantangan_s256(&verifier), mode, sekarang)
        .await
        .map_err(|_| MulaiGagal::TidakTersedia)?;
    oidc.negara
        .simpan(
            &state,
            &Catatan {
                ikat: hash_hex(&ikat),
                nonce,
                verifier,
                kembali,
                mode,
                pengguna_id,
                sesi_id,
                peran,
            },
        )
        .await
        .map_err(|_| MulaiGagal::TidakTersedia)?;
    Ok((url, cookie_ikat(&ikat)))
}

/// Count the request against the caller's address. `Ok(None)` lets it through; `Ok(Some(res))` is
/// the answer to send instead (429, or the "try later" redirect when Redis is down).
async fn periksa_batas(s: &AdminState, ip: &str) -> Option<Response> {
    match s.batas_ip.hitung(ip).await {
        Ok(Putusan::Lolos) => None,
        Ok(Putusan::Ditolak { coba_lagi_detik }) => {
            Some(Galat::dibatasi(coba_lagi_detik).into_response())
        }
        Err(_) => Some(alihkan(&tujuan(Mode::Login, Sebab::TidakTersedia), vec![])),
    }
}

#[derive(Deserialize, Default)]
struct QueryMulai {
    #[serde(default)]
    kembali: Option<String>,
}

/// `GET /admin/v1/auth/oidc/mulai`
pub(super) async fn mulai(
    State(s): State<AdminState>,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RawQuery(query): RawQuery,
) -> Result<Response, Galat> {
    let Some(oidc) = s.oidc.clone() else {
        return Err(Galat::tidak_ditemukan());
    };
    if let Some(res) = periksa_batas(&s, &sumber_ip(&headers, peer)).await {
        return Ok(res);
    }
    let q: QueryMulai = match query.as_deref() {
        None | Some("") => QueryMulai::default(),
        Some(teks) if teks.len() <= PANJANG_MAKS_QUERY => {
            serde_urlencoded::from_str(teks).map_err(|_| galat_kembali())?
        }
        Some(_) => return Err(galat_kembali()),
    };
    let kembali = match q.kembali {
        None => "/".to_owned(),
        Some(k) if kembali_sah(&k) => k,
        Some(_) => return Err(galat_kembali()),
    };
    match mulai_alur(&s, &oidc, &headers, Mode::Login, kembali, None).await {
        Ok((url, cookie)) => Ok(alihkan(&url, vec![cookie])),
        Err(MulaiGagal::TidakTersedia) => {
            Ok(alihkan(&tujuan(Mode::Login, Sebab::TidakTersedia), vec![]))
        }
    }
}

/// What the callback reads from its query. Not `Debug`: `code` and `state` are credentials.
#[derive(Deserialize, Default)]
struct QueryCallback {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// Where the callback ends and which cookies it sets.
struct Akhir {
    lokasi: String,
    cookies: Vec<HeaderValue>,
}

impl Akhir {
    fn sebab(mode: Mode, sebab: Sebab) -> Self {
        Self {
            lokasi: tujuan(mode, sebab),
            cookies: Vec::new(),
        }
    }
}

/// `GET /admin/v1/auth/oidc/callback`
pub(super) async fn callback(
    State(s): State<AdminState>,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RawQuery(query): RawQuery,
) -> Result<Response, Galat> {
    let Some(oidc) = s.oidc.clone() else {
        return Err(Galat::tidak_ditemukan());
    };
    let ip = sumber_ip(&headers, peer);
    if let Some(res) = periksa_batas(&s, &ip).await {
        return Ok(res);
    }
    let q: QueryCallback = match query.as_deref() {
        Some(teks) if teks.len() <= PANJANG_MAKS_QUERY => {
            serde_urlencoded::from_str(teks).unwrap_or_default()
        }
        _ => QueryCallback::default(),
    };
    let akhir = selesaikan(&s, &oidc, &headers, &ip, q).await;
    Ok(alihkan(&akhir.lokasi, akhir.cookies))
}

fn catat_tolak(alasan: &'static str) {
    tracing::warn!(alasan, "admin: login SSO ditolak");
}

/// The callback's whole decision, from the consumed state to the final redirect.
async fn selesaikan(
    s: &AdminState,
    oidc: &Layanan,
    headers: &HeaderMap,
    ip: &str,
    q: QueryCallback,
) -> Akhir {
    let sekarang = (s.jam)();
    let gagal = |sebab| Akhir::sebab(Mode::Login, sebab);

    // The state is ours only if it has the shape we make; then it is consumed, once.
    let Some(state) = q.state.as_deref().filter(|t| bentuk_acak(t)) else {
        catat_tolak("state_tidak_valid");
        return gagal(Sebab::Gagal);
    };
    let catatan = match oidc.negara.ambil(state).await {
        Ok(Ambil::Ada(c)) => c,
        Ok(Ambil::Terpakai) => {
            catat_tolak("state_terpakai");
            return gagal(Sebab::Gagal);
        }
        Ok(Ambil::TidakAda) => {
            catat_tolak("state_kedaluwarsa");
            return gagal(Sebab::Kedaluwarsa);
        }
        Err(_) => return gagal(Sebab::TidakTersedia),
    };
    let mode = catatan.mode;

    // The browser that comes back must be the one that started: its cookie hashes to the record.
    let terikat = ikat_dari_cookie(headers)
        .is_some_and(|ikat| sama_waktu_tetap(&hash_hex(&ikat), &catatan.ikat));
    if !terikat {
        catat_tolak("ikat_tidak_cocok");
        return Akhir::sebab(mode, Sebab::Gagal);
    }

    // The identity provider reported a problem: a closed reason, and its text is dropped.
    if let Some(error) = q.error.as_deref() {
        let sebab = sebab_dari_error(error);
        catat_tolak("idp_error");
        return Akhir::sebab(mode, sebab);
    }
    let Some(kode) = q
        .code
        .as_deref()
        .filter(|c| !c.is_empty() && c.len() <= 2048)
    else {
        catat_tolak("kode_hilang");
        return Akhir::sebab(mode, Sebab::Gagal);
    };

    let id_token = match oidc.tukar_kode(kode, &catatan.verifier, sekarang).await {
        Ok(t) => t,
        Err(GalatIdp::TidakTersedia) => return Akhir::sebab(mode, Sebab::TidakTersedia),
        Err(_) => {
            catat_tolak("kode_ditolak");
            return Akhir::sebab(mode, Sebab::Gagal);
        }
    };
    let identitas = match oidc
        .verifikasi_id_token(&id_token, &catatan.nonce, sekarang)
        .await
    {
        Ok(i) => i,
        Err(GalatIdp::TidakTersedia) => return Akhir::sebab(mode, Sebab::TidakTersedia),
        Err(GalatIdp::TokenTidakValid(alasan)) => {
            catat_tolak(alasan.label());
            return Akhir::sebab(mode, Sebab::Gagal);
        }
        Err(GalatIdp::Ditolak) => return Akhir::sebab(mode, Sebab::Gagal),
    };

    match mode {
        Mode::Login => masuk(s, oidc, headers, ip, &catatan.kembali, identitas).await,
        Mode::Tautkan => tautkan(s, oidc, ip, &catatan, &identitas.subjek).await,
    }
}

/// Login mode: the verified identity becomes a session, a code step, or a refusal.
async fn masuk(
    s: &AdminState,
    oidc: &Layanan,
    headers: &HeaderMap,
    ip: &str,
    kembali: &str,
    identitas: idtoken::IdentitasSso,
) -> Akhir {
    let sekarang = (s.jam)();
    let ua = user_agent(headers);
    let tidak_tersedia = || Akhir::sebab(Mode::Login, Sebab::TidakTersedia);

    let akun = match sso::cari_akun(&s.pool, oidc.issuer(), &identitas.subjek).await {
        Ok(a) => a,
        Err(e) => {
            tracing::error!(error = %e, "admin: pencarian tautan SSO gagal");
            return tidak_tersedia();
        }
    };
    // An unknown subject and an inactive account get the same answer; both leave a failed row (the
    // subject is not in it).
    let aktif = match akun {
        Some(a) if a.aktif => a.pengguna_id,
        other => {
            audit_metode(
                s,
                other.map(|a| a.pengguna_id),
                HasilLogin::Gagal,
                None,
                ip,
                &ua,
                MetodeLogin::Sso,
            )
            .await;
            catat_tolak(if other.is_some() {
                "akun_nonaktif"
            } else {
                "akun_tidak_terdaftar"
            });
            return Akhir::sebab(Mode::Login, Sebab::AkunTidakTerdaftar);
        }
    };

    let kembali = if kembali_sah(kembali) { kembali } else { "/" };
    let perlu_kode = match perlu_langkah_kode(s, aktif, identitas.mfa_terbukti).await {
        Ok(b) => b,
        Err(_) => return tidak_tersedia(),
    };
    if perlu_kode {
        // The row for this login is written when the code step issues the session
        // (`chk_sesi_wajib`: a `berhasil` row needs a session), as for the password path.
        return match s
            .pra_sesi
            .terbitkan(aktif, JenisPraSesi::Mfa, MetodeLogin::Sso, sekarang)
            .await
        {
            Ok(token) => Akhir {
                lokasi: "/login?langkah=mfa".to_owned(),
                cookies: vec![cookie_pra_sesi(&token)],
            },
            Err(e) => {
                tracing::error!(error = %e, "admin: token pra-sesi SSO gagal disimpan");
                tidak_tersedia()
            }
        };
    }

    let token = TokenSesi::baru();
    let sesi = match s
        .sesi
        .terbitkan_metode(
            aktif,
            &token.hash(),
            ua.as_deref(),
            sekarang,
            identitas.mfa_terbukti,
            MetodeLogin::Sso,
        )
        .await
    {
        Ok(sesi) => sesi,
        Err(e) => {
            tracing::error!(error = %e, "admin: penerbitan sesi SSO gagal");
            return tidak_tersedia();
        }
    };
    if !catat_login_berhasil(s, aktif, sesi.sesi_id, ip, &ua, MetodeLogin::Sso).await {
        // No session without a trail.
        let _ = s.sesi.cabut(&token.hash()).await;
        return tidak_tersedia();
    }
    Akhir {
        lokasi: kembali.to_owned(),
        cookies: vec![cookie_sesi(&token)],
    }
}

/// Link mode: the verified identity is linked to the account that asked, if it is free.
async fn tautkan(
    s: &AdminState,
    oidc: &Layanan,
    ip: &str,
    catatan: &Catatan,
    subjek: &str,
) -> Akhir {
    let (Some(pengguna_id), Some(sesi_id), Some(peran)) = (
        catatan.pengguna_id,
        catatan.sesi_id,
        catatan
            .peran
            .as_deref()
            .and_then(|p| p.parse::<Peran>().ok()),
    ) else {
        catat_tolak("catatan_tautan_rusak");
        return Akhir::sebab(Mode::Tautkan, Sebab::Gagal);
    };
    let pelaku = PelakuMandiri {
        pengguna_id,
        peran,
        sesi_id: sesi_id.to_string(),
        sumber_ip: ip.to_owned(),
    };
    let sebab = match sso::tautkan_mandiri(&s.pool, &pelaku, oidc.issuer(), subjek, (s.jam)()).await
    {
        Ok(HasilTautan::Berhasil) => Sebab::Tertaut,
        Ok(HasilTautan::AkunSudahTertaut | HasilTautan::IdentitasDipakai) => {
            catat_tolak("identitas_sudah_tertaut");
            Sebab::SudahTertaut
        }
        Err(sso::GalatSso::PenggunaTidakAktif) => {
            catat_tolak("akun_nonaktif");
            Sebab::Gagal
        }
        Err(sso::GalatSso::SesiTidakAktif) => {
            catat_tolak("sesi_tidak_aktif");
            Sebab::Gagal
        }
        Err(e) => {
            tracing::error!(error = %e, "admin: penautan SSO gagal");
            Sebab::TidakTersedia
        }
    };
    Akhir::sebab(Mode::Tautkan, sebab)
}

fn keadaan_tidak_cocok(sebab: &'static str) -> Galat {
    let (tipe, detail) = match sebab {
        "sso_tidak_aktif" => ("sso_disabled", "SSO is not enabled."),
        "sudah_tertaut" => (
            "already_linked",
            "The account is already linked to an SSO identity.",
        ),
        "tidak_tertaut" => (
            "not_linked",
            "The account is not linked to an SSO identity.",
        ),
        "kata_sandi_dimatikan" => (
            "password_login_disabled",
            "Password login is turned off, so unlinking would leave no way to log in.",
        ),
        _ => (
            "conflict",
            "The call does not fit the SSO state of the account.",
        ),
    };
    Galat::konflik_tipe(ProblemKodeAdmin::SsoKeadaanTidakCocok, tipe, detail)
}

/// `POST /admin/v1/auth/me/sso/tautkan`: after the password is typed again, the identity provider
/// URL of a login in link mode. The page navigates to it.
pub(super) async fn tautkan_mandiri(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: JsonGerbang<SsoMandiriRequest>,
) -> Result<Response, Galat> {
    let p = awal(&s, &method, &headers, peer, "tautkanSsoMandiri").await?;
    // A stolen session plus the password must not attach the attacker's identity to a TOTP account:
    // with `POOLROUTER_OIDC_MFA_CLAIM` set that identity would later skip the victim's code step for
    // good. The same fresh step-up as the other sensitive operations (no TOTP: passes), checked
    // before the limiter slot and the password, so a refusal costs neither.
    super::gerbang::periksa_mfa_segar(&s, &p.peminta)?;
    let req = body.ambil()?;
    let Some(oidc) = s.oidc.clone() else {
        return Err(keadaan_tidak_cocok("sso_tidak_aktif"));
    };
    // State mismatches are not guesses: they take no limiter slot.
    let tertaut = sso::sudah_tertaut(&s.pool, p.peminta.pengguna_id)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "admin: pembacaan tautan SSO gagal");
            Galat::layanan()
        })?;
    if tertaut {
        return Err(keadaan_tidak_cocok("sudah_tertaut"));
    }
    cadangkan(&s, &p).await?;
    if !password_cocok(&s, &p, req.password).await? {
        return Err(reautentikasi_gagal(&s, &p, Aksi::TautkanSso).await);
    }
    let (url, cookie) = mulai_alur(
        &s,
        &oidc,
        &headers,
        Mode::Tautkan,
        HALAMAN_KEAMANAN.to_owned(),
        Some((p.peminta.pengguna_id, p.peminta.sesi_id, p.peminta.peran)),
    )
    .await
    .map_err(|MulaiGagal::TidakTersedia| Galat::layanan_coba_lagi(5))?;
    bersihkan(&s, &p).await;
    let mut res = (StatusCode::OK, axum::Json(SsoTautkanUrl { url })).into_response();
    res.headers_mut().insert(header::SET_COOKIE, cookie);
    Ok(res)
}

/// `POST /admin/v1/auth/me/sso/lepas`: remove the caller's link, after the password is typed
/// again. Refused when the password could not get the account back in (it is switched off for
/// this account by `POOLROUTER_ADMIN_LOGIN_PASSWORD`): the unlink would lock the user out.
pub(super) async fn lepas_mandiri(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: JsonGerbang<SsoMandiriRequest>,
) -> Result<Response, Galat> {
    let p = awal(&s, &method, &headers, peer, "lepasSsoMandiri").await?;
    let req = body.ambil()?;
    let pengguna_id = p.peminta.pengguna_id;
    let tertaut = sso::sudah_tertaut(&s.pool, pengguna_id)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "admin: pembacaan tautan SSO gagal");
            Galat::layanan()
        })?;
    if !tertaut {
        return Err(keadaan_tidak_cocok("tidak_tertaut"));
    }
    if !password_diizinkan(&s, pengguna_id, (s.jam)()).await? {
        return Err(keadaan_tidak_cocok("kata_sandi_dimatikan"));
    }
    cadangkan(&s, &p).await?;
    if !password_cocok(&s, &p, req.password).await? {
        return Err(reautentikasi_gagal(&s, &p, Aksi::LepasSso).await);
    }
    let pelaku = PelakuMandiri {
        pengguna_id,
        peran: p.peminta.peran,
        sesi_id: p.peminta.sesi_id.to_string(),
        sumber_ip: p.peminta.sumber_ip.clone(),
    };
    match sso::lepas_mandiri(&s.pool, &pelaku).await {
        Ok(true) => {
            bersihkan(&s, &p).await;
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        Ok(false) => Err(keadaan_tidak_cocok("tidak_tertaut")),
        Err(e) => {
            tracing::error!(error = %e, "admin: pelepasan SSO gagal");
            Err(Galat::layanan())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kembali_accepts_same_origin_paths_only() {
        for sah in [
            "/",
            "/clients",
            "/clients/ab12?tab=log&x=1",
            "/a/b#frag",
            "/%2F",
        ] {
            assert!(kembali_sah(sah), "{sah}");
        }
        for salah in [
            "",
            "clients",
            "//evil.example",
            "///evil.example",
            "/\\evil.example",
            "/a\\b",
            "https://evil.example",
            "javascript:alert(1)",
            "/\t/evil.example",
            "/\n/evil.example",
            "/\r/evil.example",
            "/\u{0}x",
            "/ x",
            "/é",
            "\\\\evil.example",
        ] {
            assert!(!kembali_sah(salah), "{salah:?}");
        }
        assert!(!kembali_sah(&format!(
            "/{}",
            "a".repeat(PANJANG_MAKS_KEMBALI)
        )));
    }

    #[test]
    fn idp_errors_map_to_a_closed_set() {
        assert_eq!(sebab_dari_error("access_denied"), Sebab::DitolakIdp);
        assert_eq!(sebab_dari_error("login_required"), Sebab::DitolakIdp);
        assert_eq!(sebab_dari_error("server_error"), Sebab::TidakTersedia);
        assert_eq!(
            sebab_dari_error("temporarily_unavailable"),
            Sebab::TidakTersedia
        );
        for lain in ["invalid_request", "unauthorized_client", "<script>", ""] {
            assert_eq!(sebab_dari_error(lain), Sebab::Gagal, "{lain}");
        }
    }

    #[test]
    fn destinations_use_the_login_page_or_the_account_page() {
        assert_eq!(tujuan(Mode::Login, Sebab::Gagal), "/login?sso=gagal");
        assert_eq!(
            tujuan(Mode::Tautkan, Sebab::Tertaut),
            "/keamanan?sso=tertaut"
        );
    }

    #[test]
    fn binding_cookie_must_have_the_shape_we_issue() {
        let nilai = acak_b64().unwrap();
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            HeaderValue::from_str(&format!("a=1; {COOKIE_OIDC}={nilai}; b=2")).unwrap(),
        );
        assert_eq!(ikat_dari_cookie(&h).as_deref(), Some(nilai.as_str()));
        for salah in [
            "",
            "pendek",
            "x".repeat(44).as_str(),
            "!".repeat(43).as_str(),
        ] {
            let mut h = HeaderMap::new();
            h.insert(
                header::COOKIE,
                HeaderValue::from_str(&format!("{COOKIE_OIDC}={salah}")).unwrap(),
            );
            assert!(ikat_dari_cookie(&h).is_none(), "{salah}");
        }
        assert!(ikat_dari_cookie(&HeaderMap::new()).is_none());
    }
}
