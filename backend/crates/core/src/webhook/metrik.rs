//! `poolrouter_webhook_total{hasil}` (ADR-0001 5a.9, ADR-0006 section 11, US-06B/US-17).
//!
//! One increment per webhook delivery attempt that wrote a `webhook_log` row,
//! emitted by the controller sender after the row is committed. `tidak_dikirim`
//! (a client with no webhook, AC-31) is not an attempt and writes no log row, so
//! it is not a value of this label. The five values equal `webhook_log.hasil`
//! (schema CHECK) and the admin API enum `HasilWebhook`; a webserver test pins
//! that equality, because the dashboard reads these label values back.

use metrics::counter;

pub const TOTAL: &str = "poolrouter_webhook_total";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hasil {
    Terkirim,
    GagalHttp,
    GagalJaringan,
    DitolakAllowlist,
    GagalInternal,
}

/// Every value of the label, in the order the dashboard lists them.
pub const SEMUA: [Hasil; 5] = [
    Hasil::Terkirim,
    Hasil::GagalHttp,
    Hasil::GagalJaringan,
    Hasil::DitolakAllowlist,
    Hasil::GagalInternal,
];

impl Hasil {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Terkirim => "terkirim",
            Self::GagalHttp => "gagal_http",
            Self::GagalJaringan => "gagal_jaringan",
            Self::DitolakAllowlist => "ditolak_allowlist",
            Self::GagalInternal => "gagal_internal",
        }
    }

    /// The text of `webhook_log.hasil`. `None` for `tidak_dikirim` and for any
    /// value the schema does not allow.
    pub fn dari_str(teks: &str) -> Option<Self> {
        SEMUA.into_iter().find(|h| h.as_str() == teks)
    }
}

/// Counts one committed delivery attempt.
pub fn webhook_dicatat(hasil: Hasil) {
    counter!(TOTAL, "hasil" => hasil.as_str()).increment(1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use metrics_exporter_prometheus::PrometheusBuilder;

    #[test]
    fn satu_kenaikan_per_hasil_dengan_label_hasil() {
        let recorder = PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        metrics::with_local_recorder(&recorder, || {
            webhook_dicatat(Hasil::Terkirim);
            webhook_dicatat(Hasil::GagalHttp);
            webhook_dicatat(Hasil::GagalHttp);
        });
        let out = handle.render();
        assert!(
            out.contains(r#"poolrouter_webhook_total{hasil="terkirim"} 1"#),
            "{out}"
        );
        assert!(
            out.contains(r#"poolrouter_webhook_total{hasil="gagal_http"} 2"#),
            "{out}"
        );
    }

    #[test]
    fn tidak_dikirim_dan_teks_asing_bukan_nilai_label() {
        assert_eq!(Hasil::dari_str("tidak_dikirim"), None);
        assert_eq!(Hasil::dari_str("nik"), None);
        for h in SEMUA {
            assert_eq!(Hasil::dari_str(h.as_str()), Some(h));
        }
    }
}
