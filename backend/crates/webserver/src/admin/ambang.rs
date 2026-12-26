//! Alert thresholds: `listAlertThresholds` and `updateAlertThreshold` (ADR-0006
//! section 7 item 3, BE-3).
//!
//! The five thresholds live in `konfigurasi_platform` under `ambang_alert.<nama>`
//! (migration `20261110000001`). The controller exports them as
//! `poolrouter_ambang_alert{nama}` and the static Prometheus rules compare metrics
//! with that gauge. A change here is stored at once, but it reaches the rules only
//! after the leader's next cycle (the controller exports the thresholds every 10 s)
//! and then at the rule's next evaluation. The rules read the gauge only from the
//! controller instance that reports `poolrouter_controller_leader` 1; while no
//! instance does (a failover in progress), the rules read no threshold and stay
//! silent, and `PoolRouterAmbangTidakDiekspor` fires.
//!
//! `updateAlertThreshold` is `platform_admin` only, behind the Origin and MFA
//! guards like every other platform mutation. The value check is the shared table
//! in `poolrouter_core::ambang`; the database trigger `tg_konfigurasi_f1` enforces
//! the same ranges as a second line. The update and its one `audit_konfigurasi`
//! row (old value, new value, reason) commit in the same transaction, so a failed
//! audit write leaves the old value in place.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use poolrouter_core::ambang::{AmbangAlertNama as NamaCore, GalatNilai, SEMUA, Satuan, periksa};
use poolrouter_core::audit::{
    AksiKonfigurasi, Alasan, EntitasKonfigurasi, KonfigurasiBaru, Penulis, Peran,
};
use serde_json::json;

use super::dasbor::COBA_LAGI_DETIK;
use super::gerbang::{JsonGerbang, galat_validasi, masuk};
use super::sesi::{AdminState, Galat};
use crate::api::admin::{AmbangAlert, AmbangAlertPut, FieldError};
use crate::api::enums::{AmbangAlertNama, SatuanAmbang};

const PERAN_BACA: [Peran; 2] = [Peran::PlatformAdmin, Peran::Operator];
const PERAN_UBAH: [Peran; 1] = [Peran::PlatformAdmin];

impl From<NamaCore> for AmbangAlertNama {
    fn from(n: NamaCore) -> Self {
        match n {
            NamaCore::KuotaPeringatan => Self::KuotaPeringatan,
            NamaCore::KuotaKritis => Self::KuotaKritis,
            NamaCore::DlqPesan => Self::DlqPesan,
            NamaCore::KredensialSisaHari => Self::KredensialSisaHari,
            NamaCore::AdminMfaAktifMin => Self::AdminMfaAktifMin,
        }
    }
}

impl From<Satuan> for SatuanAmbang {
    fn from(s: Satuan) -> Self {
        match s {
            Satuan::Rasio => Self::Rasio,
            Satuan::Pesan => Self::Pesan,
            Satuan::Hari => Self::Hari,
            Satuan::Admin => Self::Admin,
        }
    }
}

fn galat_db(e: &sqlx::Error) -> Galat {
    tracing::error!(error = %e, "admin: kueri ambang alert gagal");
    Galat::layanan_coba_lagi(COBA_LAGI_DETIK)
}

fn bentuk(nama: NamaCore, nilai: f64, diubah_at: DateTime<Utc>) -> AmbangAlert {
    let aturan = nama.aturan();
    AmbangAlert {
        nama: nama.into(),
        nilai,
        satuan: aturan.satuan.into(),
        batas_min: aturan.min,
        batas_maks: aturan.maks,
        diubah_at,
    }
}

pub(super) async fn list_alert_thresholds(
    State(s): State<AdminState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Result<Response, Galat> {
    masuk(
        &s,
        &Method::GET,
        &headers,
        peer,
        &PERAN_BACA,
        "listAlertThresholds",
    )
    .await?;

    let baris: Vec<(String, serde_json::Value, DateTime<Utc>)> = sqlx::query_as(
        "SELECT kunci, nilai, diubah_at FROM konfigurasi_platform WHERE starts_with(kunci, $1)",
    )
    .bind(poolrouter_core::ambang::PREFIX_KUNCI)
    .fetch_all(&s.pool)
    .await
    .map_err(|e| galat_db(&e))?;

    let mut daftar = Vec::with_capacity(SEMUA.len());
    for nama in SEMUA {
        let kunci = nama.kunci();
        // The migration seeds all five and the admin role cannot delete rows, so a
        // missing or non-numeric one is a damaged database: say so (503) instead of
        // inventing a value.
        let Some((_, nilai, diubah_at)) = baris.iter().find(|(k, _, _)| *k == kunci) else {
            tracing::error!(nama = nama.as_str(), "admin: baris ambang alert hilang");
            return Err(Galat::layanan_coba_lagi(COBA_LAGI_DETIK));
        };
        let Some(nilai) = nilai.as_f64() else {
            tracing::error!(
                nama = nama.as_str(),
                "admin: nilai ambang alert bukan angka"
            );
            return Err(Galat::layanan_coba_lagi(COBA_LAGI_DETIK));
        };
        daftar.push(bentuk(nama, nilai, *diubah_at));
    }
    Ok((StatusCode::OK, axum::Json(daftar)).into_response())
}

fn field_nilai(kode: &'static str, batas: Option<f64>) -> FieldError {
    FieldError {
        field: "nilai",
        kode,
        batas,
    }
}

pub(super) async fn update_alert_threshold(
    State(s): State<AdminState>,
    method: Method,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(nama): Path<String>,
    body: JsonGerbang<AmbangAlertPut>,
) -> Result<Response, Galat> {
    let peminta = masuk(
        &s,
        &method,
        &headers,
        peer,
        &PERAN_UBAH,
        "updateAlertThreshold",
    )
    .await?;
    let Some(nama) = NamaCore::dari_str(&nama) else {
        return Err(Galat::tidak_ditemukan());
    };
    let body = body.ambil()?;

    // Every failing field at once (AC-7): the value and the reason.
    let mut errors = Vec::new();
    let nilai = match periksa(nama, body.nilai) {
        Ok(n) => Some(n),
        Err(GalatNilai::DiLuarRentang { min, maks }) => {
            let batas = if body.nilai < min { min } else { maks };
            errors.push(field_nilai("rentang", Some(batas)));
            None
        }
        Err(GalatNilai::BukanAngka | GalatNilai::BukanBulat | GalatNilai::Presisi) => {
            errors.push(field_nilai("format", None));
            None
        }
    };
    let alasan = match Alasan::baru(body.alasan) {
        Ok(a) => Some(a),
        Err(e) => {
            let batas = if e.panjang < Alasan::MIN {
                Alasan::MIN
            } else {
                Alasan::MAX
            };
            errors.push(FieldError {
                field: "alasan",
                kode: "rentang",
                batas: Some(batas as f64),
            });
            None
        }
    };
    let (Some(nilai), Some(alasan)) = (nilai, alasan) else {
        return Err(galat_validasi(errors));
    };
    let baru = nilai.as_f64().unwrap_or(body.nilai);
    // The stored form (`5`, not `5.0`) is also what the audit row records.
    let nilai_json = serde_json::Value::Number(nilai);

    // kuota_peringatan must stay below kuota_kritis (the trigger enforces it too). Both rows are
    // locked in key order, so two concurrent changes to the pair cannot each pass against the
    // other's old value.
    let pasangan = match nama {
        NamaCore::KuotaPeringatan => Some(NamaCore::KuotaKritis),
        NamaCore::KuotaKritis => Some(NamaCore::KuotaPeringatan),
        _ => None,
    };
    let kunci_kunci: Vec<String> = std::iter::once(nama)
        .chain(pasangan)
        .map(NamaCore::kunci)
        .collect();
    let mut tx = s.pool.begin().await.map_err(|e| galat_db(&e))?;
    let terkunci: Vec<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT kunci, nilai FROM konfigurasi_platform WHERE kunci = ANY($1) ORDER BY kunci FOR UPDATE",
    )
    .bind(&kunci_kunci)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| galat_db(&e))?;
    let nilai_dari = |nama: NamaCore| -> Option<serde_json::Value> {
        let kunci = nama.kunci();
        terkunci
            .iter()
            .find(|(k, _)| *k == kunci)
            .map(|(_, v)| v.clone())
    };
    let lama = nilai_dari(nama);
    if let Some(lain) = pasangan.and_then(nilai_dari).and_then(|v| v.as_f64()) {
        let salah = match nama {
            NamaCore::KuotaPeringatan => baru >= lain,
            _ => baru <= lain,
        };
        if salah {
            return Err(galat_validasi(vec![field_nilai("urutan", Some(lain))]));
        }
    }

    let diubah_at: DateTime<Utc> = sqlx::query_scalar(
        "INSERT INTO konfigurasi_platform (kunci, nilai, diubah_at, diubah_oleh) \
         VALUES ($1, $2, now(), $3) \
         ON CONFLICT (kunci) DO UPDATE \
         SET nilai = EXCLUDED.nilai, diubah_at = now(), diubah_oleh = EXCLUDED.diubah_oleh \
         RETURNING diubah_at",
    )
    .bind(nama.kunci())
    .bind(&nilai_json)
    .bind(peminta.pengguna_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| match &e {
        // Second line behind the Rust table: the trigger refused the value.
        sqlx::Error::Database(d) if d.code().as_deref() == Some("23514") => {
            galat_validasi(vec![field_nilai("rentang", None)])
        }
        _ => galat_db(&e),
    })?;

    Penulis::baru(&mut tx)
        .catat_konfigurasi(&KonfigurasiBaru {
            pelaku: peminta.pengguna_id,
            entitas: EntitasKonfigurasi::KonfigurasiPlatform,
            entitas_id: None,
            aksi: AksiKonfigurasi::Ubah,
            nilai_lama: lama.map(|v| json!({ "nama": nama.as_str(), "nilai": v })),
            nilai_baru: Some(json!({ "nama": nama.as_str(), "nilai": nilai_json })),
            alasan,
        })
        .await
        .map_err(|e| {
            tracing::error!(error = ?e, "admin: audit konfigurasi ambang alert gagal");
            Galat::layanan_coba_lagi(COBA_LAGI_DETIK)
        })?;
    tx.commit().await.map_err(|e| galat_db(&e))?;

    Ok((StatusCode::OK, axum::Json(bentuk(nama, baru, diubah_at))).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nama_api_sama_dengan_nama_core() {
        for nama in SEMUA {
            let api: AmbangAlertNama = nama.into();
            assert_eq!(serde_json::to_value(api).unwrap(), json!(nama.as_str()));
            let balik: AmbangAlertNama = serde_json::from_value(json!(nama.as_str())).unwrap();
            assert_eq!(balik, api);
        }
    }

    #[test]
    fn satuan_api_sama_dengan_satuan_core() {
        for nama in SEMUA {
            let satuan = nama.aturan().satuan;
            let api: SatuanAmbang = satuan.into();
            assert_eq!(serde_json::to_value(api).unwrap(), json!(satuan.as_str()));
        }
    }
}
