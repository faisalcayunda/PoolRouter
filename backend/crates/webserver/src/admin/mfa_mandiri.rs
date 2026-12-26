//! Self-service MFA on a live session (ADR-0011): `mulaiDaftarMfaMandiri`,
//! `konfirmasiDaftarMfaMandiri`, `nonaktifkanMfaMandiri`, `gantiKodePemulihan` and
//! `verifikasiMfaSesi`. Every role may use them on its own account.
//!
//! What the handlers guarantee:
//! - Cookie session, the `Origin` check before anything else, and `no-store` from the router
//!   layer. The body is parsed only after the session and the role check, so an unauthenticated
//!   caller learns nothing about the schema.
//! - **Password re-entry in the same request** (start, disable, regenerate): there is no state
//!   between the proof and the action, so a stolen cookie alone cannot enrol or remove an
//!   authenticator.
//! - **One limiter bucket per username**, shared with `POST /auth/login` and the code step. Each
//!   call reserves a slot atomically BEFORE it checks a password or code ([`cadangkan`]), so a
//!   locked bucket answers 429 before any secret work and parallel requests cannot all pass a
//!   check that is only counted afterwards. A complete success clears the bucket; a call that was
//!   not a guess (malformed body, MFA state mismatch) takes no slot or gives it back.
//! - **Never 401 inside a session** (the client treats any 401 as the end of the session): a wrong
//!   password or code is 403 `reautentikasi_gagal`, a call that does not fit the MFA state is 409
//!   `mfa_keadaan_tidak_cocok`.
//! - The state change, the other sessions, the stamp of this session and the `audit_akses` row
//!   are one transaction in [`MfaStore`](poolrouter_core::admin::mfa::MfaStore). A refusal writes
//!   a `ditolak` audit row on its own.
//! - The TOTP secret, the `otpauth://` URI and the recovery codes appear once, in a 200 body.
//!   Nothing here logs a password, code, secret or URI.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use poolrouter_core::admin::mfa::{Bukti, GalatMfa, Konteks};
use poolrouter_core::admin::password::PANJANG_MAKSIMUM;
use poolrouter_core::audit::{Aksi, Peran};

use super::gerbang::{JsonGerbang, Peminta, masuk};
use super::login::{cocok, username_dari};
use super::mfa::KodeMfaRequest;
use super::pembatas::HasilPeriksa;
use super::sesi::{AdminState, Galat};
use crate::api::admin::{
    KonfirmasiMfaRequest, MfaDaftar, MfaKodePemulihanRequest, MfaKonfirmasi, MfaMulaiRequest,
    MfaNonaktifRequest,
};
use crate::api::problem::ProblemKodeAdmin;

/// Who is calling and which limiter bucket the call counts against.
pub(super) struct Panggilan {
    pub(super) peminta: Peminta,
    pub(super) konteks: Konteks,
    pub(super) username: String,
}

/// Origin, session, role (any). In that order: a foreign origin must not reach the session row.
pub(super) async fn awal(
    s: &AdminState,
    method: &Method,
    headers: &HeaderMap,
    peer: SocketAddr,
    operasi: &'static str,
) -> Result<Panggilan, Galat> {
    let peminta = masuk(s, method, headers, peer, &Peran::SEMUA, operasi).await?;
    let username = username_dari(&s.pool, peminta.pengguna_id)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "admin: pencarian username gagal");
            Galat::layanan()
        })?;
    let konteks = Konteks {
        pengguna_id: peminta.pengguna_id,
        peran: peminta.peran,
        sesi_id: peminta.sesi_id,
        sumber_ip: peminta.sumber_ip.clone(),
    };
    Ok(Panggilan {
        peminta,
        konteks,
        username,
    })
}

/// Reserve one slot of the username's bucket for the secret check that is about to run; call it
/// after the body is known to be well formed. A locked bucket is 429 and nothing is checked.
pub(super) async fn cadangkan(s: &AdminState, p: &Panggilan) -> Result<(), Galat> {
    match s.pembatas.cadangkan(&p.username).await {
        Err(_) => Err(Galat::layanan()),
        Ok(HasilPeriksa::Terkunci { coba_lagi_detik }) => Err(Galat::dibatasi(coba_lagi_detik)),
        Ok(HasilPeriksa::Bebas) => Ok(()),
    }
}

/// The password typed in this request against the account's hash.
pub(super) async fn password_cocok(
    s: &AdminState,
    p: &Panggilan,
    password: String,
) -> Result<bool, Galat> {
    if password.len() > PANJANG_MAKSIMUM {
        return Ok(false);
    }
    let hash: String =
        sqlx::query_scalar("SELECT password_hash FROM admin_user WHERE pengguna_id = $1")
            .bind(p.peminta.pengguna_id)
            .fetch_one(&s.pool)
            .await
            .map_err(|e| {
                tracing::error!(error = %e, "admin: pembacaan hash gagal");
                Galat::layanan()
            })?;
    Ok(cocok(password, hash).await)
}

/// A wrong password or code: the slot reserved by [`cadangkan`] stays taken (that is the count),
/// one `ditolak` audit row, 403.
pub(super) async fn reautentikasi_gagal(s: &AdminState, p: &Panggilan, aksi: Aksi) -> Galat {
    if let Err(e) = s.mfa.catat_ditolak(&p.konteks, aksi).await {
        tracing::error!(error = %e, "admin: audit penolakan MFA gagal ditulis");
    }
    Galat::baru(StatusCode::FORBIDDEN, ProblemKodeAdmin::ReautentikasiGagal)
}

/// A complete success clears the bucket, as a successful login does.
pub(super) async fn bersihkan(s: &AdminState, p: &Panggilan) {
    if s.pembatas.berhasil(&p.username).await.is_err() {
        tracing::warn!("admin: hitungan gagal tidak terhapus setelah MFA mandiri berhasil");
    }
}

/// Where a store refusal goes: a wrong code is a re-authentication failure, a state mismatch is
/// 409, and anything else is a storage fault (503, details in the log only).
async fn dari_galat(s: &AdminState, p: &Panggilan, aksi: Aksi, e: GalatMfa) -> Galat {
    match e {
        GalatMfa::KodeTidakCocok | GalatMfa::KodeSudahDipakai => {
            reautentikasi_gagal(s, p, aksi).await
        }
        GalatMfa::KeadaanTidakCocok | GalatMfa::PendaftaranKedaluwarsa => {
            // Not a guess: the slot goes back.
            if s.pembatas.lepas(&p.username).await.is_err() {
                tracing::warn!("admin: slot pembatas tidak dikembalikan");
            }
            Galat::baru(StatusCode::CONFLICT, ProblemKodeAdmin::MfaKeadaanTidakCocok)
        }
        e => {
            tracing::error!(error = %e, "admin: operasi MFA mandiri gagal");
            Galat::layanan()
        }
    }
}

/// Exactly one of a TOTP code and a recovery code; neither or both is a client error and does not
/// count as a guess.
fn pilih_bukti<'a>(
    kode: Option<&'a str>,
    kode_pemulihan: Option<&'a str>,
) -> Result<Bukti<'a>, Galat> {
    match (kode, kode_pemulihan) {
        (Some(k), None) => Ok(Bukti::Totp(k.trim())),
        (None, Some(k)) => Ok(Bukti::Pemulihan(k.trim())),
        _ => Err(Galat::baru(
            StatusCode::UNPROCESSABLE_ENTITY,
            ProblemKodeAdmin::ValidasiGagal,
        )),
    }
}

/// `POST /admin/v1/auth/me/mfa/daftar`
pub(super) async fn mulai_daftar(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: JsonGerbang<MfaMulaiRequest>,
) -> Result<Response, Galat> {
    let p = awal(&s, &method, &headers, peer, "mulaiDaftarMfaMandiri").await?;
    let req = body.ambil()?;
    cadangkan(&s, &p).await?;
    if !password_cocok(&s, &p, req.password).await? {
        return Err(reautentikasi_gagal(&s, &p, Aksi::DaftarMfa).await);
    }
    let pendaftaran = match s.mfa.daftar(&p.konteks, (s.jam)()).await {
        Ok(d) => d,
        Err(e) => return Err(dari_galat(&s, &p, Aksi::DaftarMfa, e).await),
    };
    bersihkan(&s, &p).await;
    // Issuer `PoolRouter`, label the username, no external service (AC-12).
    let uri = format!(
        "otpauth://totp/PoolRouter:{}?secret={}&issuer=PoolRouter&algorithm=SHA1&digits=6&period=30",
        url_encode(&p.username),
        pendaftaran.rahasia()
    );
    Ok((
        StatusCode::OK,
        axum::Json(MfaDaftar {
            otpauth_uri: uri,
            rahasia_base32: pendaftaran.rahasia().to_owned(),
            kedaluwarsa_at: pendaftaran.kedaluwarsa_at,
        }),
    )
        .into_response())
}

/// `POST /admin/v1/auth/me/mfa/daftar/konfirmasi`
pub(super) async fn konfirmasi_daftar(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: JsonGerbang<KonfirmasiMfaRequest>,
) -> Result<Response, Galat> {
    let p = awal(&s, &method, &headers, peer, "konfirmasiDaftarMfaMandiri").await?;
    let req = body.ambil()?;
    cadangkan(&s, &p).await?;
    match s
        .mfa
        .konfirmasi(&p.konteks, req.kode_totp.trim(), (s.jam)())
        .await
    {
        Ok(kode) => {
            bersihkan(&s, &p).await;
            Ok((
                StatusCode::OK,
                axum::Json(MfaKonfirmasi {
                    kode_pemulihan: kode.daftar().to_vec(),
                }),
            )
                .into_response())
        }
        Err(e) => Err(dari_galat(&s, &p, Aksi::DaftarMfa, e).await),
    }
}

/// `POST /admin/v1/auth/me/mfa/nonaktifkan`
pub(super) async fn nonaktifkan(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: JsonGerbang<MfaNonaktifRequest>,
) -> Result<Response, Galat> {
    let p = awal(&s, &method, &headers, peer, "nonaktifkanMfaMandiri").await?;
    let req = body.ambil()?;
    let bukti = pilih_bukti(req.kode.as_deref(), req.kode_pemulihan.as_deref())?;
    cadangkan(&s, &p).await?;
    if !password_cocok(&s, &p, req.password).await? {
        return Err(reautentikasi_gagal(&s, &p, Aksi::NonaktifkanMfa).await);
    }
    match s.mfa.nonaktifkan(&p.konteks, bukti, (s.jam)()).await {
        Ok(()) => {
            bersihkan(&s, &p).await;
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        Err(e) => Err(dari_galat(&s, &p, Aksi::NonaktifkanMfa, e).await),
    }
}

/// `POST /admin/v1/auth/me/mfa/kode-pemulihan`
pub(super) async fn ganti_kode_pemulihan(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: JsonGerbang<MfaKodePemulihanRequest>,
) -> Result<Response, Galat> {
    let p = awal(&s, &method, &headers, peer, "gantiKodePemulihan").await?;
    let req = body.ambil()?;
    cadangkan(&s, &p).await?;
    if !password_cocok(&s, &p, req.password).await? {
        return Err(reautentikasi_gagal(&s, &p, Aksi::GantiKodePemulihan).await);
    }
    match s
        .mfa
        .ganti_kode_pemulihan(&p.konteks, req.kode.trim(), (s.jam)())
        .await
    {
        Ok(kode) => {
            bersihkan(&s, &p).await;
            Ok((
                StatusCode::OK,
                axum::Json(MfaKonfirmasi {
                    kode_pemulihan: kode.daftar().to_vec(),
                }),
            )
                .into_response())
        }
        Err(e) => Err(dari_galat(&s, &p, Aksi::GantiKodePemulihan, e).await),
    }
}

/// `POST /admin/v1/auth/me/mfa/verifikasi`: step-up. A fresh code stamps this session.
pub(super) async fn verifikasi_sesi(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: JsonGerbang<KodeMfaRequest>,
) -> Result<Response, Galat> {
    let p = awal(&s, &method, &headers, peer, "verifikasiMfaSesi").await?;
    let req = body.ambil()?;
    let bukti = pilih_bukti(req.kode.as_deref(), req.kode_pemulihan.as_deref())?;
    cadangkan(&s, &p).await?;
    match s.mfa.verifikasi_sesi(&p.konteks, bukti, (s.jam)()).await {
        Ok(()) => {
            bersihkan(&s, &p).await;
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        Err(e) => Err(dari_galat(&s, &p, Aksi::VerifikasiMfa, e).await),
    }
}

/// Percent-encode the `otpauth://` label (RFC 3986 unreserved set kept).
fn url_encode(teks: &str) -> String {
    let mut out = String::with_capacity(teks.len());
    for b in teks.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}
