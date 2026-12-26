//! Alert thresholds the admin can change (ADR-0006 section 7 item 3, BE-3).
//!
//! The five thresholds are stored in `konfigurasi_platform` under
//! `ambang_alert.<nama>`, exported by the controller as the gauge
//! `poolrouter_ambang_alert{nama}` and compared with metrics by the static
//! Prometheus rules (`deploy/compose/monitoring/aturan.yml`). This module is the
//! one Rust table of names, units and ranges. The same ranges are enforced in
//! the database by `tg_konfigurasi_f1` (migration `20261110000001`); both sides
//! are tested against the same boundary values, so a change needs both.
//!
//! The closed set is also the closed label set of `nama` (ADR-0001 5a.9): no
//! caller can invent a label value.

use serde_json::Number;

/// Prefix of every threshold key in `konfigurasi_platform`.
pub const PREFIX_KUNCI: &str = "ambang_alert.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AmbangAlertNama {
    KuotaPeringatan,
    KuotaKritis,
    DlqPesan,
    KredensialSisaHari,
    AdminMfaAktifMin,
}

/// Every threshold, in the order the admin API lists them.
pub const SEMUA: [AmbangAlertNama; 5] = [
    AmbangAlertNama::KuotaPeringatan,
    AmbangAlertNama::KuotaKritis,
    AmbangAlertNama::DlqPesan,
    AmbangAlertNama::KredensialSisaHari,
    AmbangAlertNama::AdminMfaAktifMin,
];

/// Unit of a threshold, as the admin API reports it (`satuan`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Satuan {
    /// Fraction of the effective quota, 0..1.
    Rasio,
    /// Messages in the dead-letter queues.
    Pesan,
    /// Days.
    Hari,
    /// Platform admins.
    Admin,
}

impl Satuan {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rasio => "rasio",
            Self::Pesan => "pesan",
            Self::Hari => "hari",
            Self::Admin => "admin",
        }
    }
}

/// Default, range and kind of one threshold.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aturan {
    pub bawaan: f64,
    pub min: f64,
    pub maks: f64,
    /// Whole numbers only. Otherwise the value is a ratio with at most two
    /// decimals.
    pub bulat: bool,
    pub satuan: Satuan,
}

impl AmbangAlertNama {
    /// Value of the metric label `nama` and of the path parameter.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::KuotaPeringatan => "kuota_peringatan",
            Self::KuotaKritis => "kuota_kritis",
            Self::DlqPesan => "dlq_pesan",
            Self::KredensialSisaHari => "kredensial_sisa_hari",
            Self::AdminMfaAktifMin => "admin_mfa_aktif_min",
        }
    }

    pub fn dari_str(teks: &str) -> Option<Self> {
        SEMUA.into_iter().find(|n| n.as_str() == teks)
    }

    /// Key in `konfigurasi_platform`.
    pub fn kunci(self) -> String {
        format!("{PREFIX_KUNCI}{}", self.as_str())
    }

    /// The threshold for a stored key; `None` for any other key, including an
    /// unknown `ambang_alert.*` key.
    pub fn dari_kunci(kunci: &str) -> Option<Self> {
        kunci.strip_prefix(PREFIX_KUNCI).and_then(Self::dari_str)
    }

    /// Defaults are the numbers of ADR-0006; the ranges are assumptions of
    /// migration `20261110000001` (the ADR gives none).
    pub fn aturan(self) -> Aturan {
        match self {
            Self::KuotaPeringatan => Aturan {
                bawaan: 0.80,
                min: 0.50,
                maks: 0.99,
                bulat: false,
                satuan: Satuan::Rasio,
            },
            // The floor is 0.51, not 0.50: kritis must stay strictly above peringatan
            // (floor 0.50), so 0.50 could never be stored.
            Self::KuotaKritis => Aturan {
                bawaan: 0.95,
                min: 0.51,
                maks: 1.00,
                bulat: false,
                satuan: Satuan::Rasio,
            },
            Self::DlqPesan => Aturan {
                bawaan: 0.0,
                min: 0.0,
                maks: 10_000.0,
                bulat: true,
                satuan: Satuan::Pesan,
            },
            Self::KredensialSisaHari => Aturan {
                bawaan: 30.0,
                min: 1.0,
                maks: 365.0,
                bulat: true,
                satuan: Satuan::Hari,
            },
            Self::AdminMfaAktifMin => Aturan {
                bawaan: 2.0,
                min: 1.0,
                maks: 10.0,
                bulat: true,
                satuan: Satuan::Admin,
            },
        }
    }
}

/// Why a value was refused. Maps to a 422 on field `nilai`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GalatNilai {
    /// Not a finite number.
    BukanAngka,
    /// A whole-number threshold got a fraction.
    BukanBulat,
    /// A ratio with more than two decimals.
    Presisi,
    /// Outside `min..=maks`.
    DiLuarRentang { min: f64, maks: f64 },
}

/// Checks `nilai` against the rules of `nama` and returns the JSON number to
/// store. A ratio is stored with at most two decimals, so what the admin typed
/// is what the database and the gauge hold.
pub fn periksa(nama: AmbangAlertNama, nilai: f64) -> Result<Number, GalatNilai> {
    let aturan = nama.aturan();
    if !nilai.is_finite() {
        return Err(GalatNilai::BukanAngka);
    }
    if aturan.bulat {
        if nilai.fract() != 0.0 {
            return Err(GalatNilai::BukanBulat);
        }
    } else {
        let sen = nilai * 100.0;
        if (sen - sen.round()).abs() > 1e-9 {
            return Err(GalatNilai::Presisi);
        }
    }
    let nilai = if aturan.bulat {
        nilai
    } else {
        (nilai * 100.0).round() / 100.0
    };
    if nilai < aturan.min || nilai > aturan.maks {
        return Err(GalatNilai::DiLuarRentang {
            min: aturan.min,
            maks: aturan.maks,
        });
    }
    if aturan.bulat {
        Ok(Number::from(nilai as i64))
    } else {
        Number::from_f64(nilai).ok_or(GalatNilai::BukanAngka)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nama_dan_kunci_berputar_penuh() {
        for n in SEMUA {
            assert_eq!(AmbangAlertNama::dari_str(n.as_str()), Some(n));
            assert_eq!(AmbangAlertNama::dari_kunci(&n.kunci()), Some(n));
        }
        assert_eq!(AmbangAlertNama::dari_str("lainnya"), None);
        assert_eq!(AmbangAlertNama::dari_kunci("ambang_alert.lainnya"), None);
        assert_eq!(AmbangAlertNama::dari_kunci("prioritas_maks"), None);
    }

    #[test]
    fn bawaan_adalah_angka_adr_dan_lolos_aturannya() {
        let harap = [
            (AmbangAlertNama::KuotaPeringatan, 0.80),
            (AmbangAlertNama::KuotaKritis, 0.95),
            (AmbangAlertNama::DlqPesan, 0.0),
            (AmbangAlertNama::KredensialSisaHari, 30.0),
            (AmbangAlertNama::AdminMfaAktifMin, 2.0),
        ];
        for (nama, nilai) in harap {
            assert_eq!(nama.aturan().bawaan, nilai, "{}", nama.as_str());
            assert!(periksa(nama, nilai).is_ok(), "{}", nama.as_str());
        }
    }

    #[test]
    fn batas_rentang_per_kunci() {
        use AmbangAlertNama::*;
        let tolak = |n, v| matches!(periksa(n, v), Err(GalatNilai::DiLuarRentang { .. }));
        for (nama, min, maks) in [
            (KuotaPeringatan, 0.50, 0.99),
            (KuotaKritis, 0.51, 1.00),
            (DlqPesan, 0.0, 10_000.0),
            (KredensialSisaHari, 1.0, 365.0),
            (AdminMfaAktifMin, 1.0, 10.0),
        ] {
            assert!(periksa(nama, min).is_ok(), "{nama:?} min");
            assert!(periksa(nama, maks).is_ok(), "{nama:?} maks");
            let langkah = if nama.aturan().bulat { 1.0 } else { 0.01 };
            assert!(tolak(nama, maks + langkah), "{nama:?} di atas maks");
            assert!(tolak(nama, min - langkah), "{nama:?} di bawah min");
        }
    }

    #[test]
    fn pecahan_pada_kunci_bulat_dan_presisi_rasio_ditolak() {
        assert_eq!(
            periksa(AmbangAlertNama::DlqPesan, 2.5),
            Err(GalatNilai::BukanBulat)
        );
        assert_eq!(
            periksa(AmbangAlertNama::KuotaKritis, 0.955),
            Err(GalatNilai::Presisi)
        );
        assert_eq!(
            periksa(AmbangAlertNama::KuotaKritis, f64::NAN),
            Err(GalatNilai::BukanAngka)
        );
    }

    #[test]
    fn nilai_disimpan_sebagai_angka_yang_diketik() {
        assert_eq!(
            periksa(AmbangAlertNama::KuotaPeringatan, 0.8)
                .unwrap()
                .to_string(),
            "0.8"
        );
        assert_eq!(
            periksa(AmbangAlertNama::KuotaKritis, 0.95)
                .unwrap()
                .to_string(),
            "0.95"
        );
        assert_eq!(
            periksa(AmbangAlertNama::KredensialSisaHari, 45.0)
                .unwrap()
                .to_string(),
            "45"
        );
    }
}
