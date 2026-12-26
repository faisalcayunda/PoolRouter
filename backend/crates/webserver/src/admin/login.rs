//! `POST /admin/v1/auth/login` (ADR-0003 rev 5 §3.6).
//!
//! What the handler guarantees:
//! - The `Origin` check runs before anything else, including the body.
//! - Unknown user, inactive user and wrong password are the same 401
//!   `kredensial_salah`, and cost the same: a missing user is verified against
//!   a fixed dummy hash, so response time does not name the account.
//! - 5 checks per username in 15 minutes (shared with the code step and the self-service MFA calls)
//!   lock that username for 15 minutes (429 `login_dibatasi` with `Retry-After`); a locked
//!   request does no password work at all. Only a full success clears the count.
//! - Every attempt writes `audit_login` (no password, no typed username). A
//!   login that cannot be audited is undone: the session is deleted and the
//!   answer is 503, never a cookie for an unrecorded session.
//! - Success is 204 with `__Host-pr_session`; the token appears only there. A user with active
//!   TOTP gets 200 `{langkah: "mfa"}` and a pre-session cookie instead (ADR-0011); a user without
//!   TOTP gets the session at once, for every role.
//! - `POOLROUTER_ADMIN_LOGIN_PASSWORD` can refuse the password for an account. A refused login is
//!   verified against the dummy hash like an unknown user and answers the same 401, so the
//!   answer does not say that the password was right.

use std::net::{IpAddr, SocketAddr};
use std::sync::OnceLock;

use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use poolrouter_core::admin::TokenSesi;
use poolrouter_core::admin::mfa::kebijakan;
use poolrouter_core::admin::password::{
    KebijakanPassword, PANJANG_MAKSIMUM, ParameterArgon2, hash_password, verifikasi_password,
};
use poolrouter_core::admin::pengguna::cari_login;
use poolrouter_core::admin::pra_sesi::JenisPraSesi;
use poolrouter_core::audit::{AksiLogin, HasilLogin, LoginBaru, MetodeLogin, Peran, catat_login};
use poolrouter_core::config::LoginPassword;
use uuid::Uuid;

use super::pembatas::HasilPeriksa;
use super::sesi::{AdminState, COOKIE_SESI, Galat, periksa_origin};
use crate::api::admin::{Langkah, LangkahLogin, LoginRequest, MetodeAuth};
use crate::api::enums::ModePassword;
use crate::api::problem::ProblemKodeAdmin;

/// The pre-session cookie name (AC-9, MF2).
pub(super) const COOKIE_PRA_SESI: &str = "__Host-pr_mfa";

const PANJANG_USERNAME: std::ops::RangeInclusive<usize> = 3..=100;

/// A valid argon2id hash of a throwaway string, made once. Unknown users are
/// verified against it so they cost what a real user costs.
fn hash_palsu() -> &'static str {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| {
        hash_password(
            "hash-palsu-untuk-menyamakan-waktu",
            KebijakanPassword::f0(),
            ParameterArgon2::OWASP,
        )
        .map(|h| h.to_string())
        .unwrap_or_default()
    })
}

/// The address recorded in `audit_login` and in the denial row
/// (`gerbang::masuk`). Behind the reverse proxy the peer is the proxy, so
/// `X-Real-IP` wins when it is a well-formed address; the admin listener is
/// internal-only, so only the proxy can set it.
pub(super) fn sumber_ip(headers: &HeaderMap, peer: SocketAddr) -> String {
    headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<IpAddr>().ok())
        .unwrap_or_else(|| peer.ip())
        .to_string()
}

pub(super) fn user_agent(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.chars().take(512).collect())
}

pub(super) fn cookie_sesi(token: &TokenSesi) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{COOKIE_SESI}={}; Path=/; HttpOnly; Secure; SameSite=Strict",
        token.sebagai_b64()
    ))
    .expect("token base64url selalu ASCII")
}

/// `__Host-pr_mfa` (AC-9): same hardening as the session cookie, but 5 minutes.
/// The `__Host-` prefix itself forbids `Domain` and forces `Path=/`.
pub(super) fn cookie_pra_sesi(token: &str) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{COOKIE_PRA_SESI}={token}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age={}",
        poolrouter_core::admin::UMUR_DETIK
    ))
    .expect("token base64url selalu ASCII")
}

/// Does this user still owe a code after the first factor? Decided by whether TOTP is enrolled and
/// active, never by role or environment (ADR-0011). SSO passes `mfa_idp = true` when the ID token
/// proves a second factor under `POOLROUTER_OIDC_MFA_CLAIM`; the password path never does.
pub(super) async fn perlu_langkah_kode(
    s: &AdminState,
    pengguna_id: Uuid,
    mfa_idp: bool,
) -> Result<bool, Galat> {
    let aktif = s.mfa.aktif(pengguna_id).await.map_err(|e| {
        tracing::error!(error = %e, "admin: pembacaan status MFA gagal");
        Galat::layanan()
    })?;
    Ok(kebijakan::langkah_kode(aktif, mfa_idp))
}

/// May this account use the password at all under `POOLROUTER_ADMIN_LOGIN_PASSWORD`?
pub(super) async fn password_diizinkan(
    s: &AdminState,
    pengguna_id: Uuid,
    sekarang: chrono::DateTime<chrono::Utc>,
) -> Result<bool, Galat> {
    match s.login_password {
        LoginPassword::Semua => Ok(true),
        LoginPassword::Mati => Ok(false),
        LoginPassword::PlatformAdmin => Ok(super::gerbang::peran_aktif(s, pengguna_id, sekarang)
            .await?
            .contains(&Peran::PlatformAdmin)),
    }
}

/// `GET /admin/v1/auth/metode` (public): what the login screen may offer. It names no account.
pub(super) async fn get_metode_auth(State(s): State<AdminState>) -> axum::Json<MetodeAuth> {
    axum::Json(MetodeAuth {
        // SSO is on exactly when an issuer is configured.
        sso: s.oidc.is_some(),
        password: match s.login_password {
            LoginPassword::Semua => ModePassword::Semua,
            LoginPassword::PlatformAdmin => ModePassword::PlatformAdmin,
            LoginPassword::Mati => ModePassword::Mati,
        },
    })
}

/// The username for a user id, used to share the limiter bucket between the
/// password step and the code step (AC-11).
pub(super) async fn username_dari(
    pool: &sqlx::PgPool,
    pengguna_id: Uuid,
) -> Result<String, sqlx::Error> {
    sqlx::query_scalar("SELECT username FROM admin_user WHERE pengguna_id = $1")
        .bind(pengguna_id)
        .fetch_one(pool)
        .await
}

/// Record the `login`/`berhasil` row for a session issued after the second step, or by the SSO
/// callback (`metode` says how the first factor was proven).
pub(super) async fn catat_login_berhasil(
    s: &AdminState,
    pengguna_id: Uuid,
    sesi_id: Uuid,
    ip: &str,
    ua: &Option<String>,
    metode: MetodeLogin,
) -> bool {
    audit_metode(
        s,
        Some(pengguna_id),
        HasilLogin::Berhasil,
        Some(sesi_id),
        ip,
        ua,
        metode,
    )
    .await
}

/// Verify on a blocking thread: argon2id is deliberately slow and must not
/// stall the async workers.
pub(super) async fn cocok(password: String, hash: String) -> bool {
    tokio::task::spawn_blocking(move || verifikasi_password(&password, &hash))
        .await
        .unwrap_or(false)
}

pub(super) async fn login(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: Result<axum::Json<LoginRequest>, JsonRejection>,
) -> Result<Response, Galat> {
    periksa_origin(&method, &headers, &s.asal)?;
    let axum::Json(req) = body.map_err(|e| Galat::dari_json(&e))?;
    let sekarang = (s.jam)();
    let username = req.username.trim().to_lowercase();
    let ip = sumber_ip(&headers, peer);
    let ua = user_agent(&headers);

    // Limiter first, before any lookup or password work: reserve a slot, then verify (a count taken
    // after the check would let a parallel burst all pass it). Redis down means no login at all
    // (fail-closed): 503, no session, no password check.
    match s.pembatas.cadangkan(&username).await {
        Err(_) => return Err(Galat::layanan()),
        Ok(HasilPeriksa::Terkunci { coba_lagi_detik }) => {
            audit(&s, None, HasilLogin::Terkunci, None, &ip, &ua).await;
            return Err(Galat::dibatasi(coba_lagi_detik));
        }
        Ok(HasilPeriksa::Bebas) => {}
    }

    let pengguna = if PANJANG_USERNAME.contains(&username.chars().count()) {
        cari_login(&s.pool, &username).await.map_err(|e| {
            tracing::error!(error = %e, "admin: pencarian pengguna gagal");
            Galat::layanan()
        })?
    } else {
        None
    };

    // A refused password costs what a wrong one costs: the dummy hash is verified instead of the
    // account's, and the answer is the usual 401 below.
    let diizinkan = match &pengguna {
        Some(p) => password_diizinkan(&s, p.pengguna_id, sekarang).await?,
        None => false,
    };
    let hash = match &pengguna {
        Some(p) if diizinkan => p.password_hash.clone(),
        _ => hash_palsu().to_owned(),
    };
    let password_wajar = req.password.len() <= PANJANG_MAKSIMUM;
    let benar = password_wajar && cocok(req.password, hash).await;

    match pengguna {
        Some(p) if benar && diizinkan && p.aktif => {
            // AC-9: a user with active TOTP never gets a session from the
            // password alone. They get a short-lived pre-session cookie and a
            // `langkah` body instead. A user without TOTP gets the session below.
            if perlu_langkah_kode(&s, p.pengguna_id, false).await? {
                // No `audit_login` row here: `berhasil` needs a session
                // (`chk_sesi_wajib`) and none exists until the second step. The
                // `berhasil` row is written when that step issues the session
                // (`mfa::terbitkan_sesi_mfa`), and a wrong code is a `gagal` row.
                // The bucket is NOT cleared here: a right password that still owes a code must not
                // give the holder a fresh set of code guesses. Only an accepted code clears it
                // (`mfa::mfa`).
                let token = s
                    .pra_sesi
                    .terbitkan(
                        p.pengguna_id,
                        JenisPraSesi::Mfa,
                        MetodeLogin::Password,
                        sekarang,
                    )
                    .await
                    .map_err(|e| {
                        tracing::error!(error = %e, "admin: token pra-sesi gagal disimpan");
                        Galat::layanan()
                    })?;
                let mut res = (
                    StatusCode::OK,
                    axum::Json(LangkahLogin {
                        langkah: Langkah::Mfa,
                    }),
                )
                    .into_response();
                res.headers_mut()
                    .insert(header::SET_COOKIE, cookie_pra_sesi(&token));
                return Ok(res);
            }

            let token = TokenSesi::baru();
            let sesi = s
                .sesi
                .terbitkan(p.pengguna_id, &token.hash(), ua.as_deref(), sekarang)
                .await
                .map_err(|e| {
                    tracing::error!(error = %e, "admin: penerbitan sesi gagal");
                    Galat::layanan()
                })?;
            let dicatat = audit(
                &s,
                Some(p.pengguna_id),
                HasilLogin::Berhasil,
                Some(sesi.sesi_id),
                &ip,
                &ua,
            )
            .await;
            if !dicatat {
                // No session without a trail.
                let _ = s.sesi.cabut(&token.hash()).await;
                return Err(Galat::layanan());
            }
            if s.pembatas.berhasil(&username).await.is_err() {
                tracing::warn!("admin: hitungan gagal tidak terhapus setelah login berhasil");
            }
            let mut res = StatusCode::NO_CONTENT.into_response();
            res.headers_mut()
                .insert(header::SET_COOKIE, cookie_sesi(&token));
            Ok(res)
        }
        gagal => {
            // The slot reserved above already counts this failure.
            audit(
                &s,
                gagal.map(|p| p.pengguna_id),
                HasilLogin::Gagal,
                None,
                &ip,
                &ua,
            )
            .await;
            Err(Galat::baru(
                StatusCode::UNAUTHORIZED,
                ProblemKodeAdmin::KredensialSalah,
            ))
        }
    }
}

/// Write one password `audit_login` row. Returns whether it was written.
pub(super) async fn audit(
    s: &AdminState,
    pengguna_id: Option<Uuid>,
    hasil: HasilLogin,
    sesi_id: Option<Uuid>,
    ip: &str,
    ua: &Option<String>,
) -> bool {
    audit_metode(
        s,
        pengguna_id,
        hasil,
        sesi_id,
        ip,
        ua,
        MetodeLogin::Password,
    )
    .await
}

/// Write one `audit_login` row for a first factor of `metode`. The row never holds a typed
/// username, a password or an SSO subject. Returns whether it was written.
pub(super) async fn audit_metode(
    s: &AdminState,
    pengguna_id: Option<Uuid>,
    hasil: HasilLogin,
    sesi_id: Option<Uuid>,
    ip: &str,
    ua: &Option<String>,
    metode: MetodeLogin,
) -> bool {
    let kejadian = LoginBaru {
        pengguna_id,
        aksi: AksiLogin::Login,
        hasil,
        sesi_id: sesi_id.map(|u| u.to_string()),
        sumber_ip: Some(ip.to_owned()),
        user_agent: ua.clone(),
        metode,
    };
    let ok = async {
        let mut conn = s.pool.acquire().await.map_err(|e| e.to_string())?;
        catat_login(&mut conn, &kejadian)
            .await
            .map_err(|e| e.to_string())
    }
    .await;
    match ok {
        Ok(()) => true,
        Err(e) => {
            tracing::error!(error = %e, "admin: audit_login gagal ditulis");
            false
        }
    }
}
