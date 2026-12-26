//! Gauges of the controller job `metrik_platform` (ADR-0001 5a.9, ADR-0006
//! sections 7 and 11): queue depth and age, credential days left, admins with
//! MFA, live auditor grants, and the alert thresholds.
//!
//! The controller collects a [`SnapshotPlatform`] from PostgreSQL and hands it
//! to [`publikasi`]; this module owns the names and labels so the controller
//! (which has no `metrics` dependency) cannot invent one. The `metrics` crate
//! keeps the last value of a gauge forever, so a snapshot must list every
//! series that should be refreshed: a drained queue is an explicit zero, and a
//! client whose credential no longer counts is `NaN`, which Prometheus
//! comparisons treat as "no data" (`NaN < x` is false) instead of a stale
//! number. The same `NaN` is how a controller that lost the leader lock retires
//! its series ([`kosongkan`]): the `metrics` recorder has no remove, and an idle
//! timeout is recorder-wide (it would also expire the webserver and worker
//! gauges), so the job overwrites what it published. [`CONTROLLER_LEADER`]
//! tells Prometheus which process is the current source; the rules and the
//! dashboard read job gauges only from the instance that reports 1. Allowed labels: `upstream_pool_id`, `downstream_pool_id`,
//! `client_id` (UUIDs), `status`, `keadaan`, `nama` (closed sets). No NIK, no free text. The two route-health gauges
//! (`poolrouter_akun_keadaan`, `poolrouter_rute_akun_tersedia`) are written through [`crate::rute::metrik`].

use metrics::gauge;
use uuid::Uuid;

use crate::ambang::AmbangAlertNama;
use crate::rute::metrik as rute_metrik;
use crate::rute::sehat::KeadaanAkun;

pub const ANTREAN_KEDALAMAN: &str = "poolrouter_antrean_kedalaman";
pub const ANTREAN_UMUR_TERTUA: &str = "poolrouter_antrean_umur_tertua_seconds";
pub const KREDENSIAL_SISA_HARI: &str = "poolrouter_kredensial_sisa_hari";
pub const ADMIN_MFA_AKTIF: &str = "poolrouter_admin_mfa_aktif";
/// Auditor grants that count right now (active user, not revoked, not expired).
pub const ADMIN_AUDITOR_AKTIF: &str = "poolrouter_admin_auditor_aktif";
/// Of those, the ones without `berlaku_sampai`. Only published as a number in the `poc` environment, where an auditor grant
/// must expire (R-12); `NaN` elsewhere, so an alert on it stays silent where unbounded grants are allowed.
pub const ADMIN_AUDITOR_TANPA_BATAS: &str = "poolrouter_admin_auditor_tanpa_batas";
pub const AMBANG_ALERT: &str = "poolrouter_ambang_alert";
/// 1 while this process holds the leader lock and ran the leader jobs in its last
/// cycle, 0 otherwise. Every job gauge is read joined to `== 1` on `instance`.
pub const CONTROLLER_LEADER: &str = "poolrouter_controller_leader";

/// Label `status` of `poolrouter_antrean_kedalaman` (ADR-0001 5a.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusAntrean {
    Queued,
    Dispatched,
    InFlight,
}

impl StatusAntrean {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Dispatched => "dispatched",
            Self::InFlight => "in_flight",
        }
    }
}

/// Queue state of one upstream pool.
#[derive(Debug, Clone, PartialEq)]
pub struct AntreanPool {
    pub upstream_pool_id: Uuid,
    pub queued: u64,
    pub dispatched: u64,
    pub in_flight: u64,
    /// Age of the oldest request still waiting (`queued` or `dispatched`),
    /// 0 when nothing waits.
    pub umur_tertua_detik: f64,
}

/// Days until the earliest expiry among a client's active credentials.
#[derive(Debug, Clone, PartialEq)]
pub struct KredensialClient {
    pub client_id: Uuid,
    /// Negative when a credential that is still `aktif` is past its expiry.
    /// `None` when the client has no active credential with an expiry (or is
    /// inactive): published as `NaN`.
    pub sisa_hari: Option<f64>,
}

/// Health state of one account (ADR-0014 D3), read from Redis. `keadaan` is `None` when it could not be read: the four
/// `poolrouter_akun_keadaan` series of that account are then `NaN`.
#[derive(Debug, Clone, PartialEq)]
pub struct AkunSehat {
    pub upstream_pool_id: Uuid,
    pub keadaan: Option<KeadaanAkun>,
}

/// `poolrouter_rute_akun_tersedia` of one downstream pool; `jumlah` is `None` (published as `NaN`) when the pool has no
/// health to report.
#[derive(Debug, Clone, PartialEq)]
pub struct RuteTersedia {
    pub downstream_pool_id: Uuid,
    pub jumlah: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SnapshotPlatform {
    pub antrean: Vec<AntreanPool>,
    pub kredensial: Vec<KredensialClient>,
    /// Empty when the job has no Redis to read health from (nothing is published for health then).
    pub akun: Vec<AkunSehat>,
    pub rute_tersedia: Vec<RuteTersedia>,
    pub admin_mfa_aktif: u64,
    pub auditor_aktif: u64,
    /// `None` when the expiry rule does not apply (every environment but `poc`).
    pub auditor_tanpa_batas: Option<u64>,
    pub ambang: Vec<(AmbangAlertNama, f64)>,
}

/// Sets every gauge from `s`.
pub fn publikasi(s: &SnapshotPlatform) {
    tulis(s, false);
}

/// Overwrites every series `s` lists with `NaN`: a deposed leader stops showing
/// its last numbers as current. The label sets come from the last published
/// snapshot, because a recorder cannot enumerate its own series.
pub fn kosongkan(s: &SnapshotPlatform) {
    tulis(s, true);
}

/// `poolrouter_controller_leader`: 1 for a process that holds the lock, 0 for one
/// that does not.
pub fn tandai_leader(leader: bool) {
    gauge!(CONTROLLER_LEADER).set(if leader { 1.0 } else { 0.0 });
}

fn tulis(s: &SnapshotPlatform, kosong: bool) {
    let nilai = |v: f64| if kosong { f64::NAN } else { v };
    for p in &s.antrean {
        let pool = p.upstream_pool_id.to_string();
        for (status, jumlah) in [
            (StatusAntrean::Queued, p.queued),
            (StatusAntrean::Dispatched, p.dispatched),
            (StatusAntrean::InFlight, p.in_flight),
        ] {
            gauge!(
                ANTREAN_KEDALAMAN,
                "upstream_pool_id" => pool.clone(),
                "status" => status.as_str()
            )
            .set(nilai(jumlah as f64));
        }
        gauge!(ANTREAN_UMUR_TERTUA, "upstream_pool_id" => pool).set(nilai(p.umur_tertua_detik));
    }
    for k in &s.kredensial {
        gauge!(KREDENSIAL_SISA_HARI, "client_id" => k.client_id.to_string())
            .set(nilai(k.sisa_hari.unwrap_or(f64::NAN)));
    }
    for a in &s.akun {
        match a.keadaan {
            Some(k) if !kosong => rute_metrik::akun_keadaan(a.upstream_pool_id, k),
            _ => rute_metrik::akun_keadaan_kosong(a.upstream_pool_id),
        }
    }
    for r in &s.rute_tersedia {
        match r.jumlah {
            Some(n) if !kosong => rute_metrik::rute_akun_tersedia(r.downstream_pool_id, n),
            _ => rute_metrik::rute_akun_tersedia_kosong(r.downstream_pool_id),
        }
    }
    gauge!(ADMIN_MFA_AKTIF).set(nilai(s.admin_mfa_aktif as f64));
    gauge!(ADMIN_AUDITOR_AKTIF).set(nilai(s.auditor_aktif as f64));
    gauge!(ADMIN_AUDITOR_TANPA_BATAS)
        .set(nilai(s.auditor_tanpa_batas.map_or(f64::NAN, |n| n as f64)));
    for (nama, v) in &s.ambang {
        gauge!(AMBANG_ALERT, "nama" => nama.as_str()).set(nilai(*v));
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

    fn contoh() -> SnapshotPlatform {
        SnapshotPlatform {
            antrean: vec![AntreanPool {
                upstream_pool_id: Uuid::parse_str("aaaaaaaa-aaaa-7aaa-8aaa-aaaaaaaaaaaa").unwrap(),
                queued: 4,
                dispatched: 0,
                in_flight: 2,
                umur_tertua_detik: 125.5,
            }],
            kredensial: vec![
                KredensialClient {
                    client_id: Uuid::parse_str("bbbbbbbb-bbbb-7bbb-8bbb-bbbbbbbbbbbb").unwrap(),
                    sisa_hari: Some(12.25),
                },
                KredensialClient {
                    client_id: Uuid::parse_str("cccccccc-cccc-7ccc-8ccc-cccccccccccc").unwrap(),
                    sisa_hari: None,
                },
            ],
            akun: vec![],
            rute_tersedia: vec![],
            admin_mfa_aktif: 3,
            auditor_aktif: 2,
            auditor_tanpa_batas: Some(1),
            ambang: vec![
                (AmbangAlertNama::KuotaPeringatan, 0.8),
                (AmbangAlertNama::DlqPesan, 0.0),
            ],
        }
    }

    fn contoh_sehat() -> SnapshotPlatform {
        let mut s = contoh();
        s.akun = vec![
            AkunSehat {
                upstream_pool_id: Uuid::parse_str("dddddddd-dddd-7ddd-8ddd-dddddddddddd").unwrap(),
                keadaan: Some(KeadaanAkun::Terbuka),
            },
            AkunSehat {
                upstream_pool_id: Uuid::parse_str("eeeeeeee-eeee-7eee-8eee-eeeeeeeeeeee").unwrap(),
                keadaan: None,
            },
        ];
        s.rute_tersedia = vec![
            RuteTersedia {
                downstream_pool_id: Uuid::parse_str("ffffffff-ffff-7fff-8fff-ffffffffffff")
                    .unwrap(),
                jumlah: Some(0),
            },
            RuteTersedia {
                downstream_pool_id: Uuid::parse_str("99999999-9999-7999-8999-999999999999")
                    .unwrap(),
                jumlah: None,
            },
        ];
        s
    }

    #[test]
    fn gauge_kesehatan_rute_terbit_nol_nyata_dan_nan_untuk_yang_tidak_terbaca() {
        let out = render(|| publikasi(&contoh_sehat()));
        for harap in [
            r#"poolrouter_akun_keadaan{upstream_pool_id="dddddddd-dddd-7ddd-8ddd-dddddddddddd",keadaan="terbuka"} 1"#,
            r#"poolrouter_akun_keadaan{upstream_pool_id="dddddddd-dddd-7ddd-8ddd-dddddddddddd",keadaan="tertutup"} 0"#,
            r#"poolrouter_akun_keadaan{upstream_pool_id="eeeeeeee-eeee-7eee-8eee-eeeeeeeeeeee",keadaan="terbuka"} NaN"#,
            r#"poolrouter_rute_akun_tersedia{downstream_pool_id="ffffffff-ffff-7fff-8fff-ffffffffffff"} 0"#,
            r#"poolrouter_rute_akun_tersedia{downstream_pool_id="99999999-9999-7999-8999-999999999999"} NaN"#,
        ] {
            assert!(out.contains(harap), "{harap} tidak ada di:\n{out}");
        }
    }

    /// A deposed leader overwrites the health gauges too, so a stale 0 cannot keep `PoolRouterSemuaAkunTerbuka` firing.
    #[test]
    fn kosongkan_menimpa_gauge_kesehatan_rute_dengan_nan() {
        let s = contoh_sehat();
        let out = render(|| {
            publikasi(&s);
            kosongkan(&s);
        });
        for harap in [
            r#"poolrouter_akun_keadaan{upstream_pool_id="dddddddd-dddd-7ddd-8ddd-dddddddddddd",keadaan="terbuka"} NaN"#,
            r#"poolrouter_akun_keadaan{upstream_pool_id="dddddddd-dddd-7ddd-8ddd-dddddddddddd",keadaan="tertutup"} NaN"#,
            r#"poolrouter_rute_akun_tersedia{downstream_pool_id="ffffffff-ffff-7fff-8fff-ffffffffffff"} NaN"#,
        ] {
            assert!(out.contains(harap), "{harap} tidak ada di:\n{out}");
        }
    }

    #[test]
    fn nama_dan_label_mengikuti_katalog() {
        let out = render(|| publikasi(&contoh()));
        let pool = r#"upstream_pool_id="aaaaaaaa-aaaa-7aaa-8aaa-aaaaaaaaaaaa""#;
        for harap in [
            format!(r#"poolrouter_antrean_kedalaman{{{pool},status="queued"}} 4"#),
            format!(r#"poolrouter_antrean_kedalaman{{{pool},status="dispatched"}} 0"#),
            format!(r#"poolrouter_antrean_kedalaman{{{pool},status="in_flight"}} 2"#),
            format!(r#"poolrouter_antrean_umur_tertua_seconds{{{pool}}} 125.5"#),
            r#"poolrouter_kredensial_sisa_hari{client_id="bbbbbbbb-bbbb-7bbb-8bbb-bbbbbbbbbbbb"} 12.25"#.to_owned(),
            "poolrouter_admin_mfa_aktif 3".to_owned(),
            "poolrouter_admin_auditor_aktif 2".to_owned(),
            "poolrouter_admin_auditor_tanpa_batas 1".to_owned(),
            r#"poolrouter_ambang_alert{nama="kuota_peringatan"} 0.8"#.to_owned(),
            r#"poolrouter_ambang_alert{nama="dlq_pesan"} 0"#.to_owned(),
        ] {
            assert!(out.contains(&harap), "{harap} tidak ada di:\n{out}");
        }
    }

    #[test]
    fn client_tanpa_kredensial_berkedaluwarsa_diterbitkan_sebagai_nan() {
        let out = render(|| publikasi(&contoh()));
        assert!(
            out.contains(r#"poolrouter_kredensial_sisa_hari{client_id="cccccccc-cccc-7ccc-8ccc-cccccccccccc"} NaN"#),
            "{out}"
        );
    }

    /// Outside `poc` the expiry rule does not apply, so the series is `NaN` (no data: an alert on it stays silent), not 0.
    #[test]
    fn auditor_tanpa_batas_di_luar_poc_adalah_nan() {
        let mut s = contoh();
        s.auditor_tanpa_batas = None;
        let out = render(|| publikasi(&s));
        assert!(
            out.contains("poolrouter_admin_auditor_tanpa_batas NaN"),
            "{out}"
        );
        assert!(out.contains("poolrouter_admin_auditor_aktif 2"), "{out}");
    }

    #[test]
    fn antrean_kosong_adalah_nol_eksplisit() {
        let mut s = contoh();
        s.antrean[0].queued = 0;
        s.antrean[0].in_flight = 0;
        s.antrean[0].umur_tertua_detik = 0.0;
        let out = render(|| publikasi(&s));
        assert!(out.contains(r#"status="queued"} 0"#), "{out}");
        assert!(out.contains(r#"status="in_flight"} 0"#), "{out}");
        assert!(
            out.contains("_seconds{upstream_pool_id=\"aaaaaaaa-aaaa-7aaa-8aaa-aaaaaaaaaaaa\"} 0"),
            "{out}"
        );
    }

    #[test]
    fn kosongkan_menimpa_setiap_seri_snapshot_dengan_nan() {
        let s = contoh();
        let out = render(|| {
            publikasi(&s);
            kosongkan(&s);
        });
        let pool = r#"upstream_pool_id="aaaaaaaa-aaaa-7aaa-8aaa-aaaaaaaaaaaa""#;
        for harap in [
            format!(r#"poolrouter_antrean_kedalaman{{{pool},status="queued"}} NaN"#),
            format!(r#"poolrouter_antrean_kedalaman{{{pool},status="dispatched"}} NaN"#),
            format!(r#"poolrouter_antrean_kedalaman{{{pool},status="in_flight"}} NaN"#),
            format!(r#"poolrouter_antrean_umur_tertua_seconds{{{pool}}} NaN"#),
            r#"poolrouter_kredensial_sisa_hari{client_id="bbbbbbbb-bbbb-7bbb-8bbb-bbbbbbbbbbbb"} NaN"#.to_owned(),
            "poolrouter_admin_mfa_aktif NaN".to_owned(),
            "poolrouter_admin_auditor_aktif NaN".to_owned(),
            "poolrouter_admin_auditor_tanpa_batas NaN".to_owned(),
            r#"poolrouter_ambang_alert{nama="kuota_peringatan"} NaN"#.to_owned(),
            r#"poolrouter_ambang_alert{nama="dlq_pesan"} NaN"#.to_owned(),
        ] {
            assert!(out.contains(&harap), "{harap} tidak ada di:\n{out}");
        }
        // Only job gauges are touched; nothing is published for a pool the snapshot does not list.
        assert!(!out.contains("poolrouter_controller_leader"), "{out}");
    }

    #[test]
    fn tandai_leader_mengisi_satu_atau_nol() {
        let out = render(|| tandai_leader(true));
        assert!(out.contains("poolrouter_controller_leader 1"), "{out}");
        let out = render(|| {
            tandai_leader(true);
            tandai_leader(false);
        });
        assert!(out.contains("poolrouter_controller_leader 0"), "{out}");
    }
}
