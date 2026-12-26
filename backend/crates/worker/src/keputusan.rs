//! Hasil satu percobaan dan status berikutnya (ADR-0001 bagian 3, 5a.3;
//! passthrough mode). Murni: tanpa database, tanpa jam, tanpa jaringan.
//!
//! Dua langkah:
//!
//! 1. [`nilai_hasil`]: panggilan → `status_akses`, `error_class`, kode HTTP,
//!    dan `output` passthrough bila provider menjawab HTTP.
//! 2. [`status_final`]: hasil + kebijakan pool → `done`, `failed` dengan
//!    `failure_reason` (serta `output` terakhir bila provider menjawab HTTP),
//!    atau kembali `queued` dengan `not_before` (full jitter).

use chrono::{DateTime, Utc};
use poolrouter_core::retry::{ErrorClass, KebijakanBackoff, KeputusanRetry, SumberAcakBackoff};
use serde_json::Value;

pub use poolrouter_adapter_provider::hasil::{Akhir, nilai_hasil};

/// Status request setelah percobaan.
#[derive(Debug, Clone, PartialEq)]
pub enum StatusFinal {
    /// `done` dengan `output_payload`.
    Done(Value),
    /// `failed` dengan `failure_reason` dan opsional `output_payload` terakhir.
    Gagal(&'static str, Option<Value>),
    /// Kembali `queued` dengan `not_before` (async saja).
    Antre(DateTime<Utc>),
}

/// Putuskan status berikutnya. `nomor` adalah `attempt_count` setelah
/// percobaan ini; `ttl` adalah `ttl_expires_at` request. `ada_rute_lain`: downstream pool
/// request punya rute aktif lain, sehingga penolakan tingkat akun (401/403, kuota provider habis)
/// dijadwalkan ulang ke akun lain, bukan final (ADR-0014 D8 butir 4).
pub fn status_final(
    akhir: &Akhir,
    kebijakan: &KebijakanBackoff,
    nomor: u32,
    sekarang: DateTime<Utc>,
    ttl: DateTime<Utc>,
    acak: &dyn SumberAcakBackoff,
    ada_rute_lain: bool,
) -> StatusFinal {
    if let (None, Some(output)) = (akhir.error_class, &akhir.output) {
        return StatusFinal::Done(output.clone());
    }
    let kelas = akhir.error_class.unwrap_or(ErrorClass::Lainnya);
    match kebijakan.putuskan_rute(kelas, ada_rute_lain, nomor, sekarang, ttl, acak) {
        KeputusanRetry::Jadwalkan(not_before) => StatusFinal::Antre(not_before),
        KeputusanRetry::BatasPercobaanHabis | KeputusanRetry::MelewatiTtl => {
            StatusFinal::Gagal("retry_habis", akhir.output.clone())
        }
        KeputusanRetry::TidakDiretry => {
            StatusFinal::Gagal("provider_error_permanen", akhir.output.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upstream::ResponsMentah;
    use chrono::{Duration, TimeZone};
    use poolrouter_adapter_provider::GagalPanggilProvider;
    use poolrouter_core::retry::AcakBatasAtas;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn ok(status: u16, body: Value) -> Result<ResponsMentah, GagalPanggilProvider> {
        Ok(ResponsMentah {
            status,
            content_type: Some("application/json".to_owned()),
            body: body.to_string().into_bytes(),
            retry_after: None,
        })
    }

    fn t(detik: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(1_800_000_000 + detik, 0).unwrap()
    }

    #[test]
    fn sukses_passthrough_menyimpan_status_dan_body_utuh() {
        let body = json!({"content": [{
            "NAMA_LGKP": "Sesuai (90)", "TMPT_LHR": "Tidak Sesuai", "NIK": "0000000000000001"
        }]});
        let a = nilai_hasil(&ok(200, body.clone()), &BTreeMap::new());
        assert_eq!(a.status_akses, "berhasil");
        assert_eq!(a.error_class, None);
        assert_eq!(
            a.output,
            Some(json!({
                "http_status": 200,
                "content_type": "application/json",
                "body": body
            }))
        );
    }

    #[test]
    fn http_dipetakan_ke_tabel_error_class_dan_membawa_output_terakhir() {
        let kasus = [
            (401, ErrorClass::AuthDitolak),
            (429, ErrorClass::RateLimitProvider),
            (503, ErrorClass::ProviderSementara),
            (404, ErrorClass::Lainnya),
        ];
        for (kode, kelas) in kasus {
            let a = nilai_hasil(&ok(kode, json!({"err": kode})), &BTreeMap::new());
            assert_eq!(a.error_class, Some(kelas), "{kode}");
            assert_eq!(a.status_akses, "gagal_provider");
            assert_eq!(a.http_status, Some(kode));
            assert!(a.ada_respons);
            assert!(a.output.is_some());
        }
    }

    #[test]
    fn transport_gagal_jaringan_tanpa_respons() {
        let a = nilai_hasil(&Err(GagalPanggilProvider::Timeout), &BTreeMap::new());
        assert_eq!(a.status_akses, "gagal_jaringan");
        assert_eq!(a.error_class, Some(ErrorClass::Timeout));
        assert!(!a.ada_respons);
        assert!(a.output.is_none());
        let tls = nilai_hasil(
            &Err(GagalPanggilProvider::Tls("x".into())),
            &BTreeMap::new(),
        );
        assert_eq!(tls.error_class, Some(ErrorClass::Tls));
        assert_eq!(tls.http_status, None);
        assert!(tls.output.is_none());
    }

    #[test]
    fn penolakan_akun_diantre_bila_ada_rute_lain() {
        let p = KebijakanBackoff::default();
        for kode in [401, 403] {
            let a = nilai_hasil(&ok(kode, json!({"err": "auth"})), &BTreeMap::new());
            assert_eq!(a.error_class, Some(ErrorClass::AuthDitolak));
            assert_eq!(
                status_final(&a, &p, 1, t(0), t(3600), &AcakBatasAtas, true),
                StatusFinal::Antre(t(0) + Duration::seconds(5)),
                "{kode} dengan rute lain"
            );
            assert_eq!(
                status_final(&a, &p, 1, t(0), t(3600), &AcakBatasAtas, false),
                StatusFinal::Gagal("provider_error_permanen", a.output.clone()),
                "{kode} tanpa rute lain"
            );
            assert_eq!(
                status_final(&a, &p, 3, t(0), t(3600), &AcakBatasAtas, true),
                StatusFinal::Gagal("retry_habis", a.output.clone()),
                "batas percobaan tetap berlaku"
            );
        }
    }

    #[test]
    fn retry_full_jitter_batas_atas_dan_batasnya() {
        let p = KebijakanBackoff::default();
        let a = nilai_hasil(&ok(503, json!({"err": "busy"})), &BTreeMap::new());
        assert_eq!(
            status_final(&a, &p, 2, t(0), t(3600), &AcakBatasAtas, false),
            StatusFinal::Antre(t(0) + Duration::seconds(10))
        );
        assert_eq!(
            status_final(&a, &p, 3, t(0), t(3600), &AcakBatasAtas, false),
            StatusFinal::Gagal("retry_habis", a.output.clone())
        );
        assert_eq!(
            status_final(&a, &p, 1, t(0), t(5), &AcakBatasAtas, false),
            StatusFinal::Gagal("retry_habis", a.output.clone())
        );
    }
}
