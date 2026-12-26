//! Metrics of the route layer (ADR-0014 D10): five series, all with labels from closed sets.
//!
//! | Series | Kind | Written by |
//! |---|---|---|
//! | `poolrouter_sync_tanpa_akun_total{downstream_pool_id,kode}` | counter | webserver |
//! | `poolrouter_akun_transisi_total{upstream_pool_id,ke,sebab}` | counter | webserver, worker |
//! | `poolrouter_rute_pilih_total{downstream_pool_id,upstream_pool_id,peran}` | counter | webserver, dispatcher |
//! | `poolrouter_akun_keadaan{upstream_pool_id,keadaan}` | gauge 0/1 per state | controller job `metrik_platform` |
//! | `poolrouter_rute_akun_tersedia{downstream_pool_id}` | gauge | controller job `metrik_platform` |
//!
//! Every label value comes from a closed set: a UUID or a wire code of the downstream API. Nothing here carries a secret
//! or a NIK.

use metrics::{counter, gauge};
use uuid::Uuid;

use super::sehat::{KeadaanAkun, TransisiSehat};

pub const SYNC_TANPA_AKUN_TOTAL: &str = "poolrouter_sync_tanpa_akun_total";
pub const AKUN_TRANSISI_TOTAL: &str = "poolrouter_akun_transisi_total";
pub const RUTE_PILIH_TOTAL: &str = "poolrouter_rute_pilih_total";
pub const AKUN_KEADAAN: &str = "poolrouter_akun_keadaan";
pub const RUTE_AKUN_TERSEDIA: &str = "poolrouter_rute_akun_tersedia";

/// Which account took the token, relative to the selector's order (label `peran` of `poolrouter_rute_pilih_total`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeranRute {
    /// The first account in the selector's order.
    Utama,
    /// Another account, because the one before it refused.
    Limpahan,
    /// The token is the half-open probe of an account that is recovering.
    Probe,
}

impl PeranRute {
    pub const fn sebagai_label(self) -> &'static str {
        match self {
            Self::Utama => "utama",
            Self::Limpahan => "limpahan",
            Self::Probe => "probe",
        }
    }
}

/// Counts one token granted on the multi-route path (ADR-0014 D10). A downstream pool with one active route runs the F0
/// path and counts nothing here.
pub fn rute_pilih(downstream_pool_id: Uuid, upstream_pool_id: Uuid, peran: PeranRute) {
    counter!(
        RUTE_PILIH_TOTAL,
        "downstream_pool_id" => downstream_pool_id.to_string(),
        "upstream_pool_id" => upstream_pool_id.to_string(),
        "peran" => peran.sebagai_label()
    )
    .increment(1);
}

const SEMUA_KEADAAN: [KeadaanAkun; 4] = [
    KeadaanAkun::Tertutup,
    KeadaanAkun::Istirahat,
    KeadaanAkun::Terbuka,
    KeadaanAkun::SetengahTerbuka,
];

fn tulis_keadaan(upstream_pool_id: Uuid, keadaan: Option<KeadaanAkun>) {
    let akun = upstream_pool_id.to_string();
    for k in SEMUA_KEADAAN {
        let nilai = match keadaan {
            Some(sekarang) if sekarang == k => 1.0,
            Some(_) => 0.0,
            None => f64::NAN,
        };
        gauge!(AKUN_KEADAAN, "upstream_pool_id" => akun.clone(), "keadaan" => k.sebagai_kolom())
            .set(nilai);
    }
}

/// Sets the four `poolrouter_akun_keadaan` series of one account: 1 for `keadaan`, 0 for the others.
pub fn akun_keadaan(upstream_pool_id: Uuid, keadaan: KeadaanAkun) {
    tulis_keadaan(upstream_pool_id, Some(keadaan));
}

/// All four series of the account `NaN`: its health could not be read (Redis down), or the leader lost the lock. `NaN` is
/// "no data" to Prometheus; a stale 0 or 1 would read as a fact.
pub fn akun_keadaan_kosong(upstream_pool_id: Uuid) {
    tulis_keadaan(upstream_pool_id, None);
}

/// `poolrouter_rute_akun_tersedia`: how many active routes of the downstream pool can take a request now.
pub fn rute_akun_tersedia(downstream_pool_id: Uuid, jumlah: u32) {
    gauge!(RUTE_AKUN_TERSEDIA, "downstream_pool_id" => downstream_pool_id.to_string())
        .set(f64::from(jumlah));
}

/// `NaN`: the pool has no health to report (fewer than two active routes, health unreadable, or the leader lost the lock).
pub fn rute_akun_tersedia_kosong(downstream_pool_id: Uuid) {
    gauge!(RUTE_AKUN_TERSEDIA, "downstream_pool_id" => downstream_pool_id.to_string())
        .set(f64::NAN);
}

/// Counts one change of an account's health state that `sehat_catat.lua` reported (ADR-0014 D10). `ke` is the new state and
/// `sebab` one of `rate_limit`, `kuota_provider`, `auth`, `gagal_beruntun`, `probe_gagal`, `probe_berhasil`: both come from
/// closed sets, and the account is a UUID.
pub fn akun_transisi(upstream_pool_id: Uuid, t: &TransisiSehat) {
    counter!(
        AKUN_TRANSISI_TOTAL,
        "upstream_pool_id" => upstream_pool_id.to_string(),
        "ke" => t.ke.sebagai_kolom(),
        "sebab" => t.sebab
    )
    .increment(1);
}

/// Counts one sync answer given because no account of the downstream pool could take the request (ADR-0014 D6 butir 2).
/// `kode` is the wire code of the answer (`quota_exhausted`, `sync_share_exhausted`, `service_unavailable`). The health
/// 503 writes no `request` row, so this counter is its only trace besides the log.
pub fn sync_tanpa_akun(downstream_pool_id: Uuid, kode: &'static str) {
    counter!(
        SYNC_TANPA_AKUN_TOTAL,
        "downstream_pool_id" => downstream_pool_id.to_string(),
        "kode" => kode
    )
    .increment(1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use metrics_exporter_prometheus::PrometheusBuilder;

    #[test]
    fn satu_kenaikan_per_jawaban_dengan_label_tertutup() {
        let pool = Uuid::parse_str("22222222-2222-7222-8222-222222222222").unwrap();
        let recorder = PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        metrics::with_local_recorder(&recorder, || {
            sync_tanpa_akun(pool, "service_unavailable");
            sync_tanpa_akun(pool, "service_unavailable");
            sync_tanpa_akun(pool, "quota_exhausted");
        });
        let out = handle.render();
        for harap in [
            r#"poolrouter_sync_tanpa_akun_total{downstream_pool_id="22222222-2222-7222-8222-222222222222",kode="service_unavailable"} 2"#,
            r#"kode="quota_exhausted"} 1"#,
        ] {
            assert!(out.contains(harap), "{harap} tidak ada di:\n{out}");
        }
    }

    /// The five series of ADR-0014 D10 are all exported, and every label value is a UUID or comes from a closed set.
    #[test]
    fn lima_seri_d10_terbit_dengan_label_uuid_atau_himpunan_tertutup() {
        let dp = Uuid::parse_str("44444444-4444-7444-8444-444444444444").unwrap();
        let a = Uuid::parse_str("55555555-5555-7555-8555-555555555555").unwrap();
        let recorder = PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        metrics::with_local_recorder(&recorder, || {
            sync_tanpa_akun(dp, "service_unavailable");
            akun_transisi(
                a,
                &TransisiSehat {
                    ke: KeadaanAkun::Istirahat,
                    sebab: "rate_limit",
                },
            );
            rute_pilih(dp, a, PeranRute::Limpahan);
            akun_keadaan(a, KeadaanAkun::Terbuka);
            rute_akun_tersedia(dp, 0);
        });
        let out = handle.render();
        for harap in [
            r#"poolrouter_sync_tanpa_akun_total{downstream_pool_id="44444444-4444-7444-8444-444444444444",kode="service_unavailable"} 1"#,
            r#"poolrouter_akun_transisi_total{upstream_pool_id="55555555-5555-7555-8555-555555555555",ke="istirahat",sebab="rate_limit"} 1"#,
            r#"poolrouter_rute_pilih_total{downstream_pool_id="44444444-4444-7444-8444-444444444444",upstream_pool_id="55555555-5555-7555-8555-555555555555",peran="limpahan"} 1"#,
            r#"poolrouter_akun_keadaan{upstream_pool_id="55555555-5555-7555-8555-555555555555",keadaan="terbuka"} 1"#,
            r#"poolrouter_akun_keadaan{upstream_pool_id="55555555-5555-7555-8555-555555555555",keadaan="tertutup"} 0"#,
            r#"poolrouter_akun_keadaan{upstream_pool_id="55555555-5555-7555-8555-555555555555",keadaan="istirahat"} 0"#,
            r#"poolrouter_akun_keadaan{upstream_pool_id="55555555-5555-7555-8555-555555555555",keadaan="setengah_terbuka"} 0"#,
            r#"poolrouter_rute_akun_tersedia{downstream_pool_id="44444444-4444-7444-8444-444444444444"} 0"#,
        ] {
            assert!(out.contains(harap), "{harap} tidak ada di:\n{out}");
        }
        // Label names are exactly the documented ones, and every value is a UUID or in its closed set.
        let uuid_ok = |v: &str| Uuid::parse_str(v).is_ok();
        for baris in out.lines().filter(|b| b.starts_with("poolrouter_")) {
            let isi = baris.split_once('{').unwrap().1.split_once('}').unwrap().0;
            for pasangan in isi.split(',') {
                let (nama, nilai) = pasangan.split_once('=').unwrap();
                let nilai = nilai.trim_matches('"');
                let sah = match nama {
                    "downstream_pool_id" | "upstream_pool_id" => uuid_ok(nilai),
                    "peran" => ["utama", "limpahan", "probe"].contains(&nilai),
                    "keadaan" | "ke" => KeadaanAkun::dari_kolom(nilai).is_some(),
                    "sebab" => [
                        "rate_limit",
                        "kuota_provider",
                        "auth",
                        "gagal_beruntun",
                        "probe_gagal",
                        "probe_berhasil",
                    ]
                    .contains(&nilai),
                    "kode" => [
                        "quota_exhausted",
                        "sync_share_exhausted",
                        "service_unavailable",
                    ]
                    .contains(&nilai),
                    _ => false,
                };
                assert!(sah, "label {nama}={nilai} di {baris}");
            }
        }
    }

    #[test]
    fn keadaan_dan_rute_kosong_terbit_nan_bukan_nol() {
        let dp = Uuid::parse_str("66666666-6666-7666-8666-666666666666").unwrap();
        let a = Uuid::parse_str("77777777-7777-7777-8777-777777777777").unwrap();
        let recorder = PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        metrics::with_local_recorder(&recorder, || {
            akun_keadaan(a, KeadaanAkun::Istirahat);
            akun_keadaan_kosong(a);
            rute_akun_tersedia(dp, 2);
            rute_akun_tersedia_kosong(dp);
        });
        let out = handle.render();
        for k in ["tertutup", "istirahat", "terbuka", "setengah_terbuka"] {
            let harap = format!(
                r#"poolrouter_akun_keadaan{{upstream_pool_id="77777777-7777-7777-8777-777777777777",keadaan="{k}"}} NaN"#
            );
            assert!(out.contains(&harap), "{harap} tidak ada di:\n{out}");
        }
        assert!(
            out.contains(r#"poolrouter_rute_akun_tersedia{downstream_pool_id="66666666-6666-7666-8666-666666666666"} NaN"#),
            "{out}"
        );
    }

    #[test]
    fn transisi_akun_dihitung_dengan_label_tertutup() {
        use crate::rute::sehat::KeadaanAkun;
        let akun = Uuid::parse_str("33333333-3333-7333-8333-333333333333").unwrap();
        let recorder = PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        metrics::with_local_recorder(&recorder, || {
            let buka = TransisiSehat {
                ke: KeadaanAkun::Terbuka,
                sebab: "auth",
            };
            akun_transisi(akun, &buka);
            akun_transisi(akun, &buka);
            akun_transisi(
                akun,
                &TransisiSehat {
                    ke: KeadaanAkun::Istirahat,
                    sebab: "rate_limit",
                },
            );
        });
        let out = handle.render();
        for harap in [
            r#"poolrouter_akun_transisi_total{upstream_pool_id="33333333-3333-7333-8333-333333333333",ke="terbuka",sebab="auth"} 2"#,
            r#"ke="istirahat",sebab="rate_limit"} 1"#,
        ] {
            assert!(out.contains(harap), "{harap} tidak ada di:\n{out}");
        }
    }
}
