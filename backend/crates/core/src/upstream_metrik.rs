//! `poolrouter_upstream_attempts_total{upstream_pool_id,status_akses,error_class}`
//! (ADR-0001 5a.9; M-02, M-03).
//!
//! One increment per upstream call that returned (a response or a transport
//! failure), emitted by the worker and by the sync path of the webserver right
//! after the call, before the database write. Counting at the call, not at the
//! log write, keeps the series equal to what the provider saw: a late result
//! that the reconciler already closed (`HasilTerlambat`) or a sync result that
//! lost to the reconciler (`Kalah`) was still an attempt. An attempt closed by
//! the reconciler without a response (`tidak_diketahui`) is never counted here,
//! because nobody observed its outcome.
//!
//! Every label value comes from a closed set: a UUID, [`StatusAkses`], or
//! [`ErrorClass`]. `error_class` is left out of a successful attempt rather
//! than inventing a value for "none".

use metrics::counter;
use uuid::Uuid;

use crate::retry::ErrorClass;

pub const ATTEMPTS_TOTAL: &str = "poolrouter_upstream_attempts_total";

/// `transaction_log.status_akses` (schema CHECK).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusAkses {
    Berhasil,
    GagalProvider,
    GagalJaringan,
    TidakDiketahui,
}

impl StatusAkses {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Berhasil => "berhasil",
            Self::GagalProvider => "gagal_provider",
            Self::GagalJaringan => "gagal_jaringan",
            Self::TidakDiketahui => "tidak_diketahui",
        }
    }

    /// Maps the text the adapter produces. Anything outside the set becomes
    /// `TidakDiketahui` instead of being passed through as a label.
    pub fn dari_str(teks: &str) -> Self {
        match teks {
            "berhasil" => Self::Berhasil,
            "gagal_provider" => Self::GagalProvider,
            "gagal_jaringan" => Self::GagalJaringan,
            _ => Self::TidakDiketahui,
        }
    }
}

/// Counts one upstream attempt.
pub fn upstream_attempt(
    upstream_pool_id: Uuid,
    status_akses: StatusAkses,
    error_class: Option<ErrorClass>,
) {
    let pool = upstream_pool_id.to_string();
    match error_class {
        Some(kelas) => counter!(
            ATTEMPTS_TOTAL,
            "upstream_pool_id" => pool,
            "status_akses" => status_akses.as_str(),
            "error_class" => kelas.as_str()
        )
        .increment(1),
        None => counter!(
            ATTEMPTS_TOTAL,
            "upstream_pool_id" => pool,
            "status_akses" => status_akses.as_str()
        )
        .increment(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use metrics_exporter_prometheus::PrometheusBuilder;

    fn render(isi: impl FnOnce()) -> String {
        let recorder = PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        metrics::with_local_recorder(&recorder, isi);
        handle.render()
    }

    #[test]
    fn satu_kenaikan_per_percobaan_dengan_label_tertutup() {
        let pool = Uuid::parse_str("11111111-1111-7111-8111-111111111111").unwrap();
        let out = render(|| {
            upstream_attempt(pool, StatusAkses::Berhasil, None);
            upstream_attempt(pool, StatusAkses::GagalJaringan, Some(ErrorClass::Timeout));
            upstream_attempt(pool, StatusAkses::GagalJaringan, Some(ErrorClass::Timeout));
            upstream_attempt(
                pool,
                StatusAkses::GagalProvider,
                Some(ErrorClass::AuthDitolak),
            );
        });
        for harap in [
            r#"poolrouter_upstream_attempts_total{upstream_pool_id="11111111-1111-7111-8111-111111111111",status_akses="berhasil"} 1"#,
            r#"status_akses="gagal_jaringan",error_class="timeout"} 2"#,
            r#"status_akses="gagal_provider",error_class="auth_ditolak"} 1"#,
        ] {
            assert!(out.contains(harap), "{harap} tidak ada di:\n{out}");
        }
    }

    #[test]
    fn teks_di_luar_himpunan_menjadi_tidak_diketahui() {
        assert_eq!(StatusAkses::dari_str("berhasil"), StatusAkses::Berhasil);
        assert_eq!(
            StatusAkses::dari_str("gagal_provider"),
            StatusAkses::GagalProvider
        );
        assert_eq!(
            StatusAkses::dari_str("gagal_jaringan"),
            StatusAkses::GagalJaringan
        );
        assert_eq!(
            StatusAkses::dari_str("nik=3171"),
            StatusAkses::TidakDiketahui
        );
    }

    #[test]
    fn label_tidak_membawa_nik_atau_teks_bebas() {
        let pool = Uuid::now_v7();
        let out = render(|| {
            upstream_attempt(
                pool,
                StatusAkses::dari_str("0099887766554433"),
                Some(ErrorClass::Lainnya),
            );
        });
        assert!(!out.contains("0099887766554433"), "{out}");
        assert!(out.contains(r#"status_akses="tidak_diketahui""#), "{out}");
    }
}
