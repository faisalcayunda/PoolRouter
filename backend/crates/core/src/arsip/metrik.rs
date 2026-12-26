//! Archive metrics (ADR-0006 section 11): `poolrouter_arsip_job_total{hasil}`, `poolrouter_arsip_tertunda_hari`,
//! `poolrouter_restore_total{hasil}`.
//!
//! The worker and the controller have no `metrics` dependency of their own, so the names and the closed label sets live
//! here and cannot drift (the pattern of `platform_metrik` and `webhook::metrik`). Labels are the closed `hasil` sets
//! below and nothing else: no provider id, no NIK, no HMAC, no key, no error text. A provider id would be bounded, but
//! the archive alert needs only the totals, and a label that can name a person's data is never added "just in case".
//!
//! * `poolrouter_arsip_job_total{hasil}` counter, one per unit the archive job ran (worker, every outcome of a unit).
//! * `poolrouter_arsip_tertunda_hari` gauge, the age in days of the oldest unit that is due and not finished, as the
//!   controller sees it (0 when nothing is due). Only the controller leader publishes it, so the alert reads it joined to
//!   `poolrouter_controller_leader == 1` like every job gauge (deploy/compose/monitoring/aturan.yml).
//! * `poolrouter_restore_total{hasil}` counter, one per restore request that became `siap` or `gagal`, and one per
//!   restore that expired (worker restore loop).

use metrics::{counter, gauge};

pub const ARSIP_JOB_TOTAL: &str = "poolrouter_arsip_job_total";
pub const ARSIP_TERTUNDA_HARI: &str = "poolrouter_arsip_tertunda_hari";
pub const RESTORE_TOTAL: &str = "poolrouter_restore_total";

/// What happened to one archive unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HasilJob {
    /// Object verified, online rows released.
    Selesai,
    /// Nothing to do now (another worker holds it, inside the window, empty, already finished).
    Dilewati,
    Gagal,
}

impl HasilJob {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Selesai => "selesai",
            Self::Dilewati => "dilewati",
            Self::Gagal => "gagal",
        }
    }
}

/// What happened to a restore request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HasilRestore {
    Siap,
    Gagal,
    Kedaluwarsa,
}

impl HasilRestore {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Siap => "siap",
            Self::Gagal => "gagal",
            Self::Kedaluwarsa => "kedaluwarsa",
        }
    }
}

/// Counts one unit of the archive job.
pub fn arsip_job_dicatat(hasil: HasilJob) {
    counter!(ARSIP_JOB_TOTAL, "hasil" => hasil.as_str()).increment(1);
}

/// Counts `jumlah` restore requests with this outcome. Registers the series at 0 when `jumlah` is 0, so a rate over it is
/// defined before the first event.
pub fn restore_dicatat(hasil: HasilRestore, jumlah: u64) {
    counter!(RESTORE_TOTAL, "hasil" => hasil.as_str()).increment(jumlah);
}

/// Sets the lag of the archive, in whole days (0 = nothing due).
pub fn arsip_tertunda_hari(hari: i64) {
    gauge!(ARSIP_TERTUNDA_HARI).set(hari as f64);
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
    fn job_dan_restore_memakai_label_hasil_dari_himpunan_tertutup() {
        let out = render(|| {
            arsip_job_dicatat(HasilJob::Selesai);
            arsip_job_dicatat(HasilJob::Gagal);
            arsip_job_dicatat(HasilJob::Gagal);
            arsip_job_dicatat(HasilJob::Dilewati);
            restore_dicatat(HasilRestore::Siap, 1);
            restore_dicatat(HasilRestore::Gagal, 2);
            restore_dicatat(HasilRestore::Kedaluwarsa, 0);
        });
        for harap in [
            r#"poolrouter_arsip_job_total{hasil="selesai"} 1"#,
            r#"poolrouter_arsip_job_total{hasil="gagal"} 2"#,
            r#"poolrouter_arsip_job_total{hasil="dilewati"} 1"#,
            r#"poolrouter_restore_total{hasil="siap"} 1"#,
            r#"poolrouter_restore_total{hasil="gagal"} 2"#,
            r#"poolrouter_restore_total{hasil="kedaluwarsa"} 0"#,
        ] {
            assert!(out.contains(harap), "{harap} tidak ada di:\n{out}");
        }
    }

    #[test]
    fn tertunda_hari_adalah_gauge_tanpa_label() {
        let out = render(|| arsip_tertunda_hari(3));
        assert!(out.contains("poolrouter_arsip_tertunda_hari 3"), "{out}");
        let out = render(|| {
            arsip_tertunda_hari(3);
            arsip_tertunda_hari(0);
        });
        assert!(out.contains("poolrouter_arsip_tertunda_hari 0"), "{out}");
    }
}
