//! `createArsipRestore`, `listArsipRestore` and `listProvidersAuditor` (ADR-0006 section 8, "Pencarian arsip" option A; BE-4).
//!
//! An auditor asks for the archived `transaction_log` rows of one provider and date range to be copied into
//! `arsip_pulih`, where `searchLogByNik` can find them (`fn_auditor_cari_nik` reads that copy and writes its own
//! `cari_nik` rows with `sumber = 'arsip'`). The restore itself is a background job (`poolrouter-worker`, role
//! `pr_restore`); this module only validates, records and reports.
//!
//! What the handler guarantees:
//!
//! - **Auditor only, fresh MFA for creating.** A wrong role is `akses_ditolak` plus an audit row, like every auditor
//!   operation. Only `createArsipRestore` is a step-up operation: it starts a copy of archive rows. Listing the caller's own
//!   requests and the provider list read nothing personal.
//! - **At most `restore_aktif_maks_per_auditor` (5) active requests per auditor.** The database enforces it
//!   (`tg_restore_batas_aktif`, serialised per auditor); this module maps its SQLSTATE `54000` to 409
//!   `batas_restore_aktif`.
//! - **The range is checked here first** (12 months with a NIK, 7 days without; both are platform settings read
//!   through `fn_konfigurasi_int`), so a long range answers 422 with a field error instead of the check violation
//!   of `tg_restore_rentang`, which stays as the second line.
//! - **The NIK never leaves this function in clear text.** The request keeps `HMAC(key of the version, NIK)` for every
//!   key version found in the manifests of the range (an object carries the version it was hashed with) and the last
//!   four digits. With a NIK the HMAC list is always an array, even an empty one, because `NULL` means "no NIK" to the
//!   range trigger and would turn a targeted restore into a full one.
//! - **One transaction** writes the `minta_restore` audit row (reason, masked NIK, the HMAC of the active key
//!   version) and the request row; the deferred trigger `arsip_restore_audit_wajib` checks at commit that the audit
//!   row matches. Nothing is queued anywhere else: the worker polls the table, so no NIK travels through the broker.
//! - **A key version this server does not hold is a 409, not a smaller answer.** `kunci_hmac_tidak_tersedia`.
//!
//! `listArsipRestore` answers only the caller's own requests, newest first, and never the HMAC list.
//! `listProvidersAuditor` answers every provider's id and name (nothing else), so the auditor console can offer a choice.

use std::net::SocketAddr;

use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Months, NaiveDate, Utc};
use poolrouter_core::admin::{Nik, tersamar_audit};
use poolrouter_core::arsip::VersiKunciHmac;
use poolrouter_core::audit::{AksesBaru, Aksi, Alasan, Pelaku, Penulis, Peran, TampilanNik};
use poolrouter_core::nik_hmac::{KunciNikHmac, nik_hmac};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::gerbang::{JsonGerbang, galat_validasi, masuk, periksa_mfa_segar};
use super::sesi::{AdminState, Galat};
use crate::api::admin::{
    ArsipRestoreDiterima, ArsipRestoreItem, ArsipRestorePage, ArsipRestoreRequest, FieldError,
    ProviderAuditor, ProviderAuditorPage,
};
use crate::api::enums::StatusRestore;
use crate::api::problem::ProblemKodeAdmin;

/// Auditor-only (AC-34): a platform admin who is not an auditor is refused too.
const PERAN_AU: &[Peran] = &[Peran::Auditor];

/// Page size of `listArsipRestore`.
const BATAS_HALAMAN: i64 = 50;

/// Defaults of the two range limits when the platform setting row is absent (the migration seeds both; these are the
/// contract values AR-05).
const BULAN_DENGAN_NIK: i32 = 12;
const HARI_TANPA_NIK: i32 = 7;

/// A driver error is logged, never returned: the text can carry connection details.
fn galat_kueri(e: &sqlx::Error) -> Galat {
    tracing::error!(error = %e, "admin: kueri arsip gagal");
    Galat::layanan()
}

fn field(field: &'static str, kode: &'static str, batas: Option<f64>) -> FieldError {
    FieldError { field, kode, batas }
}

/// The NIK key of this process, or 503: without it no pseudonym can be made, and falling back to an unkeyed digest is
/// exactly what BE-4 removed.
pub(super) fn kunci_nik(s: &AdminState) -> Result<&KunciNikHmac, Galat> {
    s.kunci_nik.as_deref().ok_or_else(|| {
        tracing::error!("admin: kunci HMAC NIK belum dipasang, operasi NIK ditolak");
        Galat::layanan()
    })
}

pub(super) async fn create_arsip_restore(
    State(s): State<AdminState>,
    method: Method,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: JsonGerbang<ArsipRestoreRequest>,
) -> Result<Response, Galat> {
    let peminta = masuk(&s, &method, &headers, peer, PERAN_AU, "createArsipRestore").await?;
    periksa_mfa_segar(&s, &peminta)?;
    let body = body.ambil()?;
    let kunci = kunci_nik(&s)?;

    // Every failing field at once (AC-7).
    let mut galat = Vec::new();
    let nik = match body.nik.as_deref().map(str::trim) {
        None => None,
        Some(teks) => match Nik::parse(teks) {
            Ok(n) => Some(n),
            Err(_) => {
                galat.push(field("nik", "format", Some(Nik::PANJANG as f64)));
                None
            }
        },
    };
    let alasan = match Alasan::baru(body.alasan.clone()) {
        Ok(a) => Some(a),
        Err(_) => {
            galat.push(field("alasan", "rentang", Some(Alasan::MAX as f64)));
            None
        }
    };
    if body.sampai < body.dari {
        galat.push(field("sampai", "rentang", None));
    } else {
        // The limits are platform settings; the trigger applies the same arithmetic as a second line.
        let (bulan, hari) = batas_rentang(&s).await?;
        if nik.is_some() || body.nik.is_some() {
            let akhir = body
                .dari
                .checked_add_months(Months::new(bulan.max(0) as u32))
                .unwrap_or(NaiveDate::MAX);
            if body.sampai > akhir {
                galat.push(field(
                    "sampai",
                    "rentang_terlalu_panjang",
                    Some(f64::from(bulan)),
                ));
            }
        } else if (body.sampai - body.dari).num_days() + 1 > i64::from(hari) {
            galat.push(field(
                "sampai",
                "rentang_terlalu_panjang",
                Some(f64::from(hari)),
            ));
        }
    }
    if !galat.is_empty() {
        return Err(galat_validasi(galat));
    }
    let Some(alasan) = alasan else {
        return Err(Galat::layanan());
    };

    let ada: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM provider WHERE provider_id = $1)")
            .bind(body.provider_id)
            .fetch_one(&s.pool)
            .await
            .map_err(|e| galat_kueri(&e))?;
    if !ada {
        return Err(Galat::tidak_ditemukan());
    }

    // One HMAC per key version that an object of the range was written with.
    let filter = match &nik {
        None => None,
        Some(nik) => {
            let versi: Vec<i32> = sqlx::query_scalar(
                "SELECT DISTINCT kunci_hmac_versi FROM arsip_manifest
                  WHERE tabel_sumber = 'transaction_log' AND provider_id = $1 AND tanggal_wib BETWEEN $2 AND $3
                    AND status IN ('terverifikasi', 'online_dihapus') AND kunci_hmac_versi IS NOT NULL
                  ORDER BY kunci_hmac_versi",
            )
            .bind(body.provider_id)
            .bind(body.dari)
            .bind(body.sampai)
            .fetch_all(&s.pool)
            .await
            .map_err(|e| galat_kueri(&e))?;
            let mut larik = Vec::with_capacity(versi.len());
            for v in versi {
                let hmac = VersiKunciHmac::baru(v)
                    .ok()
                    .and_then(|ver| nik_hmac(kunci, ver, nik).ok());
                let Some(hmac) = hmac else {
                    return Err(Galat::konflik(
                        ProblemKodeAdmin::KunciHmacTidakTersedia,
                        format!("An archive object uses HMAC key version {v}."),
                    ));
                };
                larik.push(json!({ "versi": v, "hmac": hmac.as_str() }));
            }
            Some(serde_json::Value::Array(larik))
        }
    };

    let restore_id = Uuid::now_v7();
    let mut akses = AksesBaru::berhasil(
        Pelaku::baru(peminta.pengguna_id, peminta.peran),
        Aksi::MintaRestore,
    )
    .dengan_target_restore(restore_id)
    .dengan_alasan(alasan.clone())
    .dengan_tampilan_nik(TampilanNik::TidakAda)
    .dengan_filter(json!({
        "provider_id": body.provider_id,
        "dari": body.dari,
        "sampai": body.sampai,
        "dengan_nik": nik.is_some(),
    }))
    .dengan_sumber_ip(peminta.sumber_ip.clone())
    .dengan_sesi(peminta.sesi_id.to_string());
    let mut tersamar4: Option<String> = None;
    if let Some(nik) = &nik {
        let aktif = kunci.versi_aktif();
        let hmac = nik_hmac(kunci, aktif, nik).map_err(|e| {
            tracing::error!(error = %e, "admin: hmac NIK gagal");
            Galat::layanan()
        })?;
        akses = akses
            .dengan_nik_hmac(hmac)
            .dengan_kunci_hmac_versi(aktif.nilai())
            .dengan_nik_tersamar(tersamar_audit(nik.utuh().expose()));
        tersamar4 = Some(nik.utuh().expose()[12..].to_owned());
    }

    let mut tx = s.pool.begin().await.map_err(|e| galat_kueri(&e))?;
    let audit_id = Penulis::baru(&mut tx)
        .catat_akses(akses)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "admin: gagal menulis audit minta_restore");
            Galat::layanan()
        })?;
    sqlx::query(
        "INSERT INTO arsip_restore_permintaan
           (restore_id, diminta_oleh, audit_id, provider_id, rentang_mulai, rentang_selesai, nik_hmac_per_versi, nik_tersamar, alasan, status)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'antre')",
    )
    .bind(restore_id)
    .bind(peminta.pengguna_id)
    .bind(audit_id)
    .bind(body.provider_id)
    .bind(body.dari)
    .bind(body.sampai)
    .bind(filter)
    .bind(tersamar4)
    .bind(alasan.as_str())
    .execute(&mut *tx)
    .await
    .map_err(|e| match &e {
        // The trigger of AR-05 is the second line behind the check above.
        sqlx::Error::Database(d) if d.code().as_deref() == Some("23514") => {
            galat_validasi(vec![field("sampai", "rentang_terlalu_panjang", None)])
        }
        // tg_restore_batas_aktif: the auditor is at the cap of active restores (program_limit_exceeded)
        sqlx::Error::Database(d) if d.code().as_deref() == Some("54000") => Galat::konflik(
            ProblemKodeAdmin::BatasRestoreAktif,
            "The maximum number of active restore requests is reached.",
        ),
        _ => galat_kueri(&e),
    })?;
    tx.commit().await.map_err(|e| galat_kueri(&e))?;

    Ok((
        StatusCode::ACCEPTED,
        Json(ArsipRestoreDiterima {
            restore_id,
            status: StatusRestore::Antre,
        }),
    )
        .into_response())
}

/// `(months with NIK, days without NIK)` from the platform settings.
async fn batas_rentang(s: &AdminState) -> Result<(i32, i32), Galat> {
    sqlx::query_as(
        "SELECT fn_konfigurasi_int('restore_rentang_dengan_nik_maks_bulan', $1),
                fn_konfigurasi_int('restore_rentang_tanpa_nik_maks_hari', $2)",
    )
    .bind(BULAN_DENGAN_NIK)
    .bind(HARI_TANPA_NIK)
    .fetch_one(&s.pool)
    .await
    .map_err(|e| galat_kueri(&e))
}

#[derive(Deserialize)]
pub(super) struct DaftarQuery {
    status: Option<StatusRestore>,
    kursor: Option<String>,
}

#[derive(sqlx::FromRow)]
struct BarisRestore {
    restore_id: Uuid,
    provider_id: Uuid,
    rentang_mulai: NaiveDate,
    rentang_selesai: NaiveDate,
    nik_tersamar: Option<String>,
    status: String,
    diminta_at: DateTime<Utc>,
    siap_at: Option<DateTime<Utc>>,
    kedaluwarsa_at: Option<DateTime<Utc>>,
    jumlah_baris_pulih: Option<i64>,
    error_terakhir: Option<String>,
}

pub(super) async fn list_arsip_restore(
    State(s): State<AdminState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    query: Result<Query<DaftarQuery>, QueryRejection>,
) -> Result<Response, Galat> {
    let peminta = masuk(
        &s,
        &Method::GET,
        &headers,
        peer,
        PERAN_AU,
        "listArsipRestore",
    )
    .await?;
    let Ok(Query(query)) = query else {
        return Err(galat_validasi(vec![field("status", "format", None)]));
    };
    let kursor = match query.kursor.as_deref() {
        None => None,
        Some(k) => match baca_kursor(k) {
            Some(c) => Some(c),
            None => return Err(galat_validasi(vec![field("kursor", "format", None)])),
        },
    };

    // The caller's own requests only: the column is what `diminta_oleh` is, and the HMAC list is not selected at all.
    let baris: Vec<BarisRestore> = sqlx::query_as(
        "SELECT restore_id, provider_id, rentang_mulai, rentang_selesai, nik_tersamar::text AS nik_tersamar, status,
                diminta_at, siap_at, kedaluwarsa_at, jumlah_baris_pulih, error_terakhir
           FROM arsip_restore_permintaan
          WHERE diminta_oleh = $1
            AND ($2::text IS NULL OR status = $2)
            AND ($3::timestamptz IS NULL OR (diminta_at, restore_id) < ($3, $4))
          ORDER BY diminta_at DESC, restore_id DESC
          LIMIT $5",
    )
    .bind(peminta.pengguna_id)
    .bind(query.status.map(StatusRestore::as_str))
    .bind(kursor.map(|(t, _)| t))
    .bind(kursor.map(|(_, id)| id))
    .bind(BATAS_HALAMAN + 1)
    .fetch_all(&s.pool)
    .await
    .map_err(|e| galat_kueri(&e))?;

    let ada_lagi = baris.len() as i64 > BATAS_HALAMAN;
    let halaman: Vec<&BarisRestore> = baris.iter().take(BATAS_HALAMAN as usize).collect();
    let kursor_baru = if ada_lagi {
        halaman
            .last()
            .map(|b| tulis_kursor(b.diminta_at, b.restore_id))
    } else {
        None
    };
    let hasil = halaman
        .into_iter()
        .map(|b| ArsipRestoreItem {
            restore_id: b.restore_id,
            provider_id: b.provider_id,
            dari: b.rentang_mulai,
            sampai: b.rentang_selesai,
            nik_tersamar: b
                .nik_tersamar
                .as_deref()
                .map(|d| format!("************{d}")),
            status: StatusRestore::dari_kolom(&b.status).unwrap_or(StatusRestore::Gagal),
            diminta_at: b.diminta_at,
            siap_at: b.siap_at,
            kedaluwarsa_at: b.kedaluwarsa_at,
            jumlah_baris_pulih: b.jumlah_baris_pulih,
            error_terakhir: b.error_terakhir.clone(),
        })
        .collect();
    Ok(Json(ArsipRestorePage {
        baris: hasil,
        kursor: kursor_baru,
    })
    .into_response())
}

pub(super) async fn list_providers_auditor(
    State(s): State<AdminState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Result<Response, Galat> {
    masuk(
        &s,
        &Method::GET,
        &headers,
        peer,
        PERAN_AU,
        "listProvidersAuditor",
    )
    .await?;
    let baris: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT provider_id, nama FROM provider ORDER BY nama, provider_id")
            .fetch_all(&s.pool)
            .await
            .map_err(|e| galat_kueri(&e))?;
    Ok(Json(ProviderAuditorPage {
        baris: baris
            .into_iter()
            .map(|(provider_id, nama)| ProviderAuditor { provider_id, nama })
            .collect(),
    })
    .into_response())
}

/// Keyset cursor over `(diminta_at, restore_id)`: `<unix microseconds>_<uuid>`. It carries nothing secret (a time and
/// the id of a row the caller owns), and a value that does not parse is a 422 on `kursor`.
fn tulis_kursor(diminta_at: DateTime<Utc>, restore_id: Uuid) -> String {
    format!("{}_{restore_id}", diminta_at.timestamp_micros())
}

fn baca_kursor(teks: &str) -> Option<(DateTime<Utc>, Uuid)> {
    let (mikro, id) = teks.split_once('_')?;
    Some((
        DateTime::from_timestamp_micros(mikro.parse().ok()?)?,
        Uuid::parse_str(id).ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kursor_bolak_balik_dan_yang_rusak_ditolak() {
        let t = DateTime::from_timestamp_micros(1_790_000_000_123_456).unwrap();
        let id = Uuid::now_v7();
        assert_eq!(baca_kursor(&tulis_kursor(t, id)), Some((t, id)));
        assert_eq!(baca_kursor("bukan-kursor"), None);
        assert_eq!(baca_kursor("123"), None);
        assert_eq!(baca_kursor("x_y"), None);
        assert_eq!(baca_kursor(&format!("abc_{id}")), None);
    }
}
