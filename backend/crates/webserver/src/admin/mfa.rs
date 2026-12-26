//! Second login step: `POST /auth/mfa` (ADR-0006 §9, AC-10, AC-11, ADR-0011).
//!
//! Every entry point here starts from the `__Host-pr_mfa` cookie, never from a
//! session cookie: the password step already decided who the user is, and the
//! pre-session is the only thing that says so. Enrolment, disabling and the
//! step-up of a live session are in [`super::mfa_mandiri`]; there is no
//! pre-session enrolment any more.
//!
//! Invariants this module keeps:
//! - **One token, one session.** The code step only peeks at the token
//!   ([`PraSesiStore::intip`]) so a wrong code leaves it usable; it is consumed
//!   with [`PraSesiStore::pakai`] (one `GETDEL`) only after a code was accepted,
//!   so of two parallel accepted codes only one issues a session (AC-10).
//! - **Guessing is bounded by the username's bucket, not by the token.** A slot is
//!   reserved atomically before every code check (5 per 15 minutes, shared with
//!   the password and the self-service MFA calls), so parallel requests cannot
//!   all pass a check that is only counted afterwards. The token's own failure
//!   counter (fifth failure destroys it, AC-11) is a second, weaker cap.
//! - **One failure message.** TOTP and recovery-code failures are the same 401
//!   `kredensial_salah`.
//! - **Nothing sensitive is logged.** Codes and recovery codes never reach
//!   `tracing`, `audit_akses` or an error body (AC-3).

use axum::extract::ConnectInfo;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use poolrouter_core::admin::mfa::{HasilPemulihan, HasilVerifikasi};
use poolrouter_core::admin::pra_sesi::{JenisPraSesi, PraSesi};
use poolrouter_core::audit::MetodeLogin;
use serde::Deserialize;
use uuid::Uuid;

use super::login::{COOKIE_PRA_SESI, sumber_ip};
use super::pembatas::HasilPeriksa as HasilBatas;
use super::sesi::{AdminState, COOKIE_SESI, Galat, periksa_origin};
use crate::api::problem::ProblemKodeAdmin;

/// `POST /auth/mfa` body: either a TOTP code or a recovery code (AC-10).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct KodeMfaRequest {
    #[serde(default)]
    pub kode: Option<String>,
    #[serde(default)]
    pub kode_pemulihan: Option<String>,
}

// Not derived: a code must not reach a log line through `{:?}`.
impl std::fmt::Debug for KodeMfaRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KodeMfaRequest { .. }")
    }
}

/// Read the pre-session token from its cookie. Missing or empty is `None`; the
/// caller turns that into the same 401 as an unknown token.
fn token_pra_sesi(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| {
            let (nama, nilai) = pair.split_once('=')?;
            (nama.trim() == COOKIE_PRA_SESI).then(|| nilai.trim().to_owned())
        })
        .find(|v| !v.is_empty())
}

fn cookie_sesi(token: &str) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{COOKIE_SESI}={token}; Path=/; HttpOnly; Secure; SameSite=Strict"
    ))
    .expect("token base64url selalu ASCII")
}

/// Clear the pre-session cookie: the token is spent whatever happens next.
fn cookie_hapus_pra_sesi() -> HeaderValue {
    HeaderValue::from_static("__Host-pr_mfa=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0")
}

fn salah() -> Galat {
    Galat::baru(StatusCode::UNAUTHORIZED, ProblemKodeAdmin::KredensialSalah)
}

/// Resolve the cookie to a live pre-session, without spending it.
///
/// A missing cookie, an unknown token, and a token of a kind that no longer exists all land on
/// the same 401 so the response never says which one it was.
async fn pra_sesi_dari(s: &AdminState, headers: &HeaderMap) -> Result<(String, PraSesi), Galat> {
    let token = token_pra_sesi(headers).ok_or_else(salah)?;
    let pra = s.pra_sesi.intip(&token).await.map_err(|e| {
        tracing::error!(error = %e, "admin: pra-sesi tidak terbaca");
        Galat::layanan()
    })?;
    match pra {
        Some(p) if p.jenis == JenisPraSesi::Mfa => Ok((token, p)),
        Some(_) | None => Err(salah()),
    }
}

/// Issue the real session after a successful second step (AC-10).
async fn terbitkan_sesi_mfa(
    s: &AdminState,
    pengguna_id: Uuid,
    headers: &HeaderMap,
    ip: &str,
    metode: MetodeLogin,
) -> Result<Response, Galat> {
    let sekarang = (s.jam)();
    let token = poolrouter_core::admin::TokenSesi::baru();
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.chars().take(512).collect::<String>());
    let sesi = s
        .sesi
        .terbitkan_metode(
            pengguna_id,
            &token.hash(),
            ua.as_deref(),
            sekarang,
            true,
            metode,
        )
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "admin: penerbitan sesi MFA gagal");
            Galat::layanan()
        })?;
    let dicatat =
        super::login::catat_login_berhasil(s, pengguna_id, sesi.sesi_id, ip, &ua, metode).await;
    if !dicatat {
        let _ = s.sesi.cabut(&token.hash()).await;
        return Err(Galat::layanan());
    }
    let mut res = StatusCode::NO_CONTENT.into_response();
    res.headers_mut()
        .insert(header::SET_COOKIE, cookie_sesi(token.sebagai_b64()));
    res.headers_mut()
        .append(header::SET_COOKIE, cookie_hapus_pra_sesi());
    Ok(res)
}

pub(super) async fn mfa(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    body: Result<axum::Json<KodeMfaRequest>, JsonRejection>,
) -> Result<Response, Galat> {
    periksa_origin(&method, &headers, &s.asal)?;
    let axum::Json(req) = body.map_err(|e| Galat::dari_json(&e))?;
    let ip = sumber_ip(&headers, peer);
    let ua = super::login::user_agent(&headers);
    let sekarang: DateTime<Utc> = (s.jam)();
    let (token, pra) = pra_sesi_dari(&s, &headers).await?;
    let pengguna_id = pra.pengguna_id;

    // A TOTP code and a recovery code are mutually exclusive; neither, or both,
    // is a client error and does not count as a guessing attempt: it is refused before the
    // limiter slot is taken.
    let (kode, pemulihan) = match (req.kode.as_deref(), req.kode_pemulihan.as_deref()) {
        (Some(kode), None) => (Some(kode.trim()), None),
        (None, Some(kode)) => (None, Some(kode.trim())),
        _ => {
            return Err(Galat::baru(
                StatusCode::UNPROCESSABLE_ENTITY,
                ProblemKodeAdmin::ValidasiGagal,
            ));
        }
    };

    // AC-11: the code step shares the password limiter's bucket, so guessing
    // codes is bounded by the same 5-per-15-minutes rule. The slot is reserved before the code
    // is checked (one atomic Redis call), so parallel requests cannot all pass a check that is
    // only counted afterwards.
    let username = super::login::username_dari(&s.pool, pengguna_id)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "admin: pencarian username gagal");
            Galat::layanan()
        })?;
    match s.pembatas.cadangkan(&username).await {
        Err(_) => return Err(Galat::layanan()),
        Ok(HasilBatas::Terkunci { coba_lagi_detik }) => {
            // AC-11: a refused attempt is an `audit_login` row too.
            super::login::audit_metode(
                &s,
                Some(pengguna_id),
                poolrouter_core::audit::HasilLogin::Terkunci,
                None,
                &ip,
                &ua,
                pra.metode,
            )
            .await;
            return Err(Galat::dibatasi(coba_lagi_detik));
        }
        Ok(HasilBatas::Bebas) => {}
    }

    let hasil = match (kode, pemulihan) {
        (Some(kode), _) => match s.mfa.verifikasi(pengguna_id, kode, sekarang).await {
            HasilVerifikasi::Terima { .. } => Ok(()),
            HasilVerifikasi::Tolak(_) => Err(()),
        },
        (None, Some(kode)) => {
            // The store writes its own `kode_pemulihan` audit row; the session
            // id is not issued yet, so it is recorded as the pre-session's user.
            match s
                .mfa
                .pakai_kode_pemulihan(pengguna_id, kode, &ip, &pengguna_id.to_string(), sekarang)
                .await
            {
                HasilPemulihan::Terima { .. } => Ok(()),
                HasilPemulihan::Tolak(_) => Err(()),
            }
        }
        (None, None) => Err(()),
    };

    match hasil {
        Ok(()) => {
            if s.pembatas.berhasil(&username).await.is_err() {
                tracing::warn!("admin: hitungan gagal tidak terhapus setelah MFA berhasil");
            }
            // Consume the pre-session now that the code was accepted (AC-10). `pakai` is one
            // `GETDEL`: of two parallel requests that both got a code accepted, only one finds
            // the token and issues a session.
            match s.pra_sesi.pakai(&token).await {
                Ok(Some(_)) => terbitkan_sesi_mfa(&s, pengguna_id, &headers, &ip, pra.metode).await,
                Ok(None) => Err(salah()),
                Err(e) => {
                    tracing::error!(error = %e, "admin: pra-sesi tidak terpakai");
                    Err(Galat::layanan())
                }
            }
        }
        Err(()) => {
            // One generic failure for both code kinds (AC-11).
            super::login::audit_metode(
                &s,
                Some(pengguna_id),
                poolrouter_core::audit::HasilLogin::Gagal,
                None,
                &ip,
                &ua,
                pra.metode,
            )
            .await;
            // The slot reserved above already counts this failure on the user's bucket.
            let hangus = s.pra_sesi.catat_gagal(&token).await.unwrap_or(true);
            if hangus {
                tracing::info!("admin: token pra-sesi hangus setelah batas kegagalan");
            }
            Err(salah())
        }
    }
}
