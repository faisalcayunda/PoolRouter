//! Account health (ADR-0014 D3): the typed side of `sehat_catat.lua` and of the health gate in the `_rute` scripts.
//!
//! An account is one upstream pool. Its state lives in the Redis hash `pr:sehat:{<pool>}` and moves with what comes back from
//! its calls: a 429 or an exhausted provider quota makes it rest, a 401/403 or repeated 5xx and timeouts open its breaker, and
//! one half-open probe decides whether it closes again. This module holds the pure parts: how an outcome maps to an input
//! ([`kelas_sehat`]), the settings the script needs ([`KonfigurasiSehat`], read from `konfigurasi_platform` through a 30 s
//! cache), and the types of the answers. The script itself is driven by `KuotaStore::catat_sehat`.

use std::future::Future;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use chrono::{DateTime, Utc};
use sqlx::PgPool;

use crate::retry::ErrorClass;

/// What one returned call means for the account (D3 butir 3). A call that never returned, or that the reconciler closed as
/// `tidak_diketahui`, is not an input at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HasilSehat {
    /// The call succeeded.
    Ok,
    /// 429. `retry_after` is the header the provider sent, when it sent one.
    RateLimit { retry_after: Option<Duration> },
    /// The provider says the account's own quota is exhausted.
    KuotaProvider,
    /// 401 or 403.
    Auth,
    /// Timeout, connection or TLS failure, 5xx.
    GagalSementara,
    /// The account answered and passed authentication, but the answer says nothing about its health.
    Netral,
}

impl HasilSehat {
    /// The word `sehat_catat.lua` takes in `ARGV[3]`.
    pub(crate) fn kode_skrip(&self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::RateLimit { .. } => "rate_limit",
            Self::KuotaProvider => "kuota_provider",
            Self::Auth => "auth",
            Self::GagalSementara => "gagal_sementara",
            Self::Netral => "netral",
        }
    }

    /// `ARGV[4]`: whole seconds of `Retry-After`, rounded up, or `-1` when there is none.
    pub(crate) fn retry_after_detik(&self) -> i64 {
        match self {
            Self::RateLimit {
                retry_after: Some(d),
            } => {
                let detik = d.as_secs() + u64::from(d.subsec_nanos() > 0);
                // A day is already far above any ceiling the script accepts; the cap only keeps the number small.
                i64::try_from(detik.min(86_400)).unwrap_or(86_400)
            }
            _ => -1,
        }
    }
}

/// Maps the outcome of one attempt to its health input. `None` is a success. `retry_after` only matters for a rate limit.
pub fn kelas_sehat(error_class: Option<ErrorClass>, retry_after: Option<Duration>) -> HasilSehat {
    match error_class {
        None => HasilSehat::Ok,
        Some(ErrorClass::RateLimitProvider) => HasilSehat::RateLimit { retry_after },
        Some(ErrorClass::KuotaProviderHabis) => HasilSehat::KuotaProvider,
        Some(ErrorClass::AuthDitolak) => HasilSehat::Auth,
        Some(
            ErrorClass::Timeout
            | ErrorClass::Koneksi
            | ErrorClass::Tls
            | ErrorClass::ProviderSementara,
        ) => HasilSehat::GagalSementara,
        Some(ErrorClass::ResponsTidakValid | ErrorClass::Lainnya) => HasilSehat::Netral,
    }
}

/// The jitter for one `catat_sehat` call, in per mille: 800..=1200 (plus or minus 20 percent, ADR-0014 D3 butir 6), drawn from
/// the system CSPRNG because Lua has no safe source. Accounts that open together during a provider-wide outage therefore
/// leave the open state on different ticks. A failing RNG gives 1000 (no jitter): the breaker still works, only the spread is lost.
pub fn jitter_permil() -> u32 {
    let mut buf = [0u8; 8];
    if SystemRandom::new().fill(&mut buf).is_err() {
        return 1_000;
    }
    // 401 values; the bias of `% 401` over 64 bits is far below anything that matters for a jitter.
    800 + u32::try_from(u64::from_le_bytes(buf) % 401).unwrap_or(200)
}

/// The `k` field of the hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeadaanAkun {
    Tertutup,
    Istirahat,
    Terbuka,
    SetengahTerbuka,
}

impl KeadaanAkun {
    pub fn sebagai_kolom(self) -> &'static str {
        match self {
            Self::Tertutup => "tertutup",
            Self::Istirahat => "istirahat",
            Self::Terbuka => "terbuka",
            Self::SetengahTerbuka => "setengah_terbuka",
        }
    }

    pub fn dari_kolom(s: &str) -> Option<Self> {
        match s {
            "tertutup" => Some(Self::Tertutup),
            "istirahat" => Some(Self::Istirahat),
            "terbuka" => Some(Self::Terbuka),
            "setengah_terbuka" => Some(Self::SetengahTerbuka),
            _ => None,
        }
    }
}

/// What `baca_sehat` reports, exactly as stored. `sampai` is the end of a rest or of an open period, and it can lie in the past:
/// a `terbuka` account past `sampai` is waiting for its probe, and an `istirahat` account past it is rested (the gate treats
/// it as closed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusSehat {
    pub keadaan: KeadaanAkun,
    pub sampai: Option<DateTime<Utc>>,
    pub alasan: Option<&'static str>,
    pub gagal_beruntun: u32,
}

/// A change of state that `sehat_catat.lua` reports. `sebab` is one of `rate_limit`, `kuota_provider`, `auth`,
/// `gagal_beruntun`, `probe_gagal`, `probe_berhasil`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransisiSehat {
    pub ke: KeadaanAkun,
    pub sebab: &'static str,
}

/// The seven settings of ADR-0014 D3 butir 4, in seconds except the threshold. They live in `konfigurasi_platform` under
/// `akun_<field>`; the database trigger keeps them in range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KonfigurasiSehat {
    /// Rest after a 429 without `Retry-After` (1-3,600).
    pub istirahat_bawaan_detik: u32,
    /// Ceiling of the rest after a 429 (60-86,400).
    pub istirahat_maks_detik: u32,
    /// Rest after the provider reports its quota exhausted (60-86,400).
    pub istirahat_kuota_provider_detik: u32,
    /// Consecutive 5xx or timeouts before the breaker opens (1-100).
    pub ambang_gagal_beruntun: u32,
    /// First open period after consecutive failures (5-3,600).
    pub buka_dasar_detik: u32,
    /// First open period after a 401/403 (30-86,400).
    pub buka_auth_detik: u32,
    /// Ceiling of any open period (60-86,400).
    pub buka_maks_detik: u32,
}

/// Key, default and range of each setting, in the order of [`KonfigurasiSehat`].
const ATURAN: [(&str, u32, u32, u32); 7] = [
    ("akun_istirahat_bawaan_detik", 30, 1, 3_600),
    ("akun_istirahat_maks_detik", 3_600, 60, 86_400),
    ("akun_istirahat_kuota_provider_detik", 3_600, 60, 86_400),
    ("akun_ambang_gagal_beruntun", 5, 1, 100),
    ("akun_buka_dasar_detik", 30, 5, 3_600),
    ("akun_buka_auth_detik", 300, 30, 86_400),
    ("akun_buka_maks_detik", 1_800, 60, 86_400),
];

impl KonfigurasiSehat {
    /// The defaults the migration seeds. A test compares them with the seeded rows, so the two cannot drift.
    pub fn bawaan() -> Self {
        Self::dari_nilai(ATURAN.map(|(_, bawaan, _, _)| bawaan))
    }

    fn dari_nilai(n: [u32; 7]) -> Self {
        Self {
            istirahat_bawaan_detik: n[0],
            istirahat_maks_detik: n[1],
            istirahat_kuota_provider_detik: n[2],
            ambang_gagal_beruntun: n[3],
            buka_dasar_detik: n[4],
            buka_auth_detik: n[5],
            buka_maks_detik: n[6],
        }
    }

    /// The settings from `konfigurasi_platform` rows: a stored whole number in range wins, anything else (a missing row, a value
    /// the trigger would have refused) is the default for that setting.
    pub fn dari_baris(baris: &[(String, serde_json::Value)]) -> Self {
        Self::dari_nilai(ATURAN.map(|(kunci, bawaan, lo, hi)| {
            baris
                .iter()
                .find(|(k, _)| k == kunci)
                .and_then(|(_, v)| v.as_u64())
                .and_then(|v| u32::try_from(v).ok())
                .filter(|v| (lo..=hi).contains(v))
                .unwrap_or(bawaan)
        }))
    }

    /// Every value is at least 1, which is all the script needs to run (the ranges are the database's business).
    pub(crate) fn sah(&self) -> bool {
        self.sebagai_arg().iter().all(|n| *n >= 1)
    }

    /// `ARGV[5..=11]` of `sehat_catat.lua`.
    pub(crate) fn sebagai_arg(&self) -> [u32; 7] {
        [
            self.istirahat_bawaan_detik,
            self.istirahat_maks_detik,
            self.istirahat_kuota_provider_detik,
            self.ambang_gagal_beruntun,
            self.buka_dasar_detik,
            self.buka_auth_detik,
            self.buka_maks_detik,
        ]
    }
}

/// How long [`CacheKonfigurasiSehat`] keeps what it read.
const TTL_CACHE: Duration = Duration::from_secs(30);

/// How long one read of `konfigurasi_platform` may take before the cache serves what it has.
const BATAS_BACA: Duration = Duration::from_millis(500);

/// A 30 s cache of [`KonfigurasiSehat`] in front of `konfigurasi_platform`, so a hot path does not read PostgreSQL per call. A
/// change reaches a process at the latest 30 s later. One per process.
#[derive(Default)]
pub struct CacheKonfigurasiSehat {
    isi: Mutex<Option<(Instant, KonfigurasiSehat)>>,
}

impl CacheKonfigurasiSehat {
    pub fn baru() -> Self {
        Self::default()
    }

    /// The settings, at most 30 s old. A failed read is not cached: the last good value is kept (or the defaults when there
    /// is none), so an outage of PostgreSQL does not pin a failure or stop the recording of health.
    pub async fn baca(&self, db: &PgPool) -> KonfigurasiSehat {
        self.baca_pada(db, Instant::now()).await
    }

    /// [`Self::baca`] with the clock injected, so a test can step over the 30 s window.
    pub async fn baca_pada(&self, db: &PgPool, sekarang: Instant) -> KonfigurasiSehat {
        self.baca_dengan(sekarang, async {
            sqlx::query_as::<_, (String, serde_json::Value)>(
                "SELECT kunci, nilai FROM konfigurasi_platform WHERE starts_with(kunci, 'akun_')",
            )
            .fetch_all(db)
            .await
        })
        .await
    }

    /// The cache logic over any source of rows, so a test can make the source slow. The read is bounded by
    /// [`BATAS_BACA`]: this runs on the hot path of every returned call, and a PostgreSQL that does not answer (an exhausted
    /// pool, a stalled connection) must cost half a second at most, not the pool's own acquire timeout. A failed or timed-out
    /// read is not cached: the last good value (or the defaults) serves, and the next call tries again.
    async fn baca_dengan<F>(&self, sekarang: Instant, ambil: F) -> KonfigurasiSehat
    where
        F: Future<Output = Result<Vec<(String, serde_json::Value)>, sqlx::Error>>,
    {
        let terakhir = *self.isi.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((diambil, konf)) = terakhir
            && segar(diambil, sekarang)
        {
            return konf;
        }
        match tokio::time::timeout(BATAS_BACA, ambil).await {
            Ok(Ok(baris)) => {
                let konf = KonfigurasiSehat::dari_baris(&baris);
                *self.isi.lock().unwrap_or_else(|e| e.into_inner()) = Some((sekarang, konf));
                konf
            }
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "cannot read the account health settings; using the last known values");
                terakhir.map_or_else(KonfigurasiSehat::bawaan, |(_, konf)| konf)
            }
            Err(_) => {
                tracing::warn!(
                    batas_ms = BATAS_BACA.as_millis() as u64,
                    "reading the account health settings timed out; using the last known values"
                );
                terakhir.map_or_else(KonfigurasiSehat::bawaan, |(_, konf)| konf)
            }
        }
    }
}

/// Whether something read at `diambil` may still be used at `sekarang`. `sekarang` before `diambil` (a clock that was set
/// back) counts as fresh: `Instant` is monotonic, so it only happens in a test.
fn segar(diambil: Instant, sekarang: Instant) -> bool {
    sekarang.saturating_duration_since(diambil) < TTL_CACHE
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ADR-0014 D3 butir 3, one row per `ErrorClass` and the success row. `kelas_sehat` matches every class by name, so a new
    /// `ErrorClass` stops it compiling until the table says what it means for health.
    #[test]
    fn kelas_sehat_mengikuti_tabel_d3() {
        let tujuh = Some(Duration::from_secs(7));
        assert_eq!(kelas_sehat(None, None), HasilSehat::Ok);
        assert_eq!(
            kelas_sehat(None, tujuh),
            HasilSehat::Ok,
            "a header on a success is ignored"
        );
        assert_eq!(
            kelas_sehat(Some(ErrorClass::RateLimitProvider), tujuh),
            HasilSehat::RateLimit { retry_after: tujuh }
        );
        assert_eq!(
            kelas_sehat(Some(ErrorClass::RateLimitProvider), None),
            HasilSehat::RateLimit { retry_after: None }
        );
        assert_eq!(
            kelas_sehat(Some(ErrorClass::KuotaProviderHabis), tujuh),
            HasilSehat::KuotaProvider
        );
        assert_eq!(
            kelas_sehat(Some(ErrorClass::AuthDitolak), tujuh),
            HasilSehat::Auth
        );
        for sementara in [
            ErrorClass::Timeout,
            ErrorClass::Koneksi,
            ErrorClass::Tls,
            ErrorClass::ProviderSementara,
        ] {
            assert_eq!(
                kelas_sehat(Some(sementara), tujuh),
                HasilSehat::GagalSementara,
                "{sementara:?}"
            );
        }
        for netral in [ErrorClass::ResponsTidakValid, ErrorClass::Lainnya] {
            assert_eq!(
                kelas_sehat(Some(netral), tujuh),
                HasilSehat::Netral,
                "{netral:?}"
            );
        }
    }

    #[test]
    fn hasil_sehat_menjadi_argumen_skrip() {
        assert_eq!(HasilSehat::Ok.kode_skrip(), "ok");
        assert_eq!(HasilSehat::KuotaProvider.kode_skrip(), "kuota_provider");
        assert_eq!(HasilSehat::Auth.kode_skrip(), "auth");
        assert_eq!(HasilSehat::GagalSementara.kode_skrip(), "gagal_sementara");
        assert_eq!(HasilSehat::Netral.kode_skrip(), "netral");
        let rl = |d| HasilSehat::RateLimit { retry_after: d };
        assert_eq!(rl(None).kode_skrip(), "rate_limit");
        assert_eq!(rl(None).retry_after_detik(), -1);
        assert_eq!(rl(Some(Duration::ZERO)).retry_after_detik(), 0);
        assert_eq!(rl(Some(Duration::from_secs(7))).retry_after_detik(), 7);
        assert_eq!(
            rl(Some(Duration::from_millis(7_001))).retry_after_detik(),
            8,
            "rounded up: never rest less than the provider asked"
        );
        assert_eq!(
            rl(Some(Duration::from_secs(u64::MAX))).retry_after_detik(),
            86_400
        );
        assert_eq!(HasilSehat::Auth.retry_after_detik(), -1);
    }

    #[test]
    fn jitter_selalu_dalam_batas_dan_tidak_tetap() {
        let nilai: Vec<u32> = (0..2_000).map(|_| jitter_permil()).collect();
        assert!(nilai.iter().all(|j| (800..=1_200).contains(j)), "{nilai:?}");
        assert!(
            nilai.iter().any(|j| *j != nilai[0]),
            "2000 draws must not all be equal"
        );
    }

    #[test]
    fn keadaan_akun_dan_nilai_kolomnya() {
        for k in [
            KeadaanAkun::Tertutup,
            KeadaanAkun::Istirahat,
            KeadaanAkun::Terbuka,
            KeadaanAkun::SetengahTerbuka,
        ] {
            assert_eq!(KeadaanAkun::dari_kolom(k.sebagai_kolom()), Some(k));
        }
        assert_eq!(KeadaanAkun::dari_kolom("meledak"), None);
        assert_eq!(KeadaanAkun::dari_kolom(""), None);
    }

    #[test]
    fn bawaan_adalah_nilai_adr_dan_sah() {
        let b = KonfigurasiSehat::bawaan();
        assert_eq!(
            b,
            KonfigurasiSehat {
                istirahat_bawaan_detik: 30,
                istirahat_maks_detik: 3_600,
                istirahat_kuota_provider_detik: 3_600,
                ambang_gagal_beruntun: 5,
                buka_dasar_detik: 30,
                buka_auth_detik: 300,
                buka_maks_detik: 1_800,
            }
        );
        assert!(b.sah());
        let nol = KonfigurasiSehat {
            buka_maks_detik: 0,
            ..b
        };
        assert!(!nol.sah());
    }

    fn baris(kunci: &str, nilai: serde_json::Value) -> (String, serde_json::Value) {
        (kunci.to_owned(), nilai)
    }

    #[test]
    fn konfigurasi_dari_baris_memakai_nilai_sah_dan_bawaan_untuk_sisanya() {
        let dibaca = KonfigurasiSehat::dari_baris(&[
            baris("akun_ambang_gagal_beruntun", serde_json::json!(8)),
            baris("akun_buka_auth_detik", serde_json::json!(600)),
            // out of range, wrong type, fractional, negative: each falls back to its default
            baris("akun_buka_dasar_detik", serde_json::json!(4)),
            baris("akun_buka_maks_detik", serde_json::json!("1800")),
            baris("akun_istirahat_maks_detik", serde_json::json!(60.5)),
            baris("akun_istirahat_bawaan_detik", serde_json::json!(-3)),
            // another key, and an unknown akun_ key, are ignored
            baris("ekspor_batas_baris", serde_json::json!(10000)),
            baris("akun_tidak_dikenal", serde_json::json!(1)),
        ]);
        let b = KonfigurasiSehat::bawaan();
        assert_eq!(dibaca.ambang_gagal_beruntun, 8);
        assert_eq!(dibaca.buka_auth_detik, 600);
        assert_eq!(dibaca.buka_dasar_detik, b.buka_dasar_detik);
        assert_eq!(dibaca.buka_maks_detik, b.buka_maks_detik);
        assert_eq!(dibaca.istirahat_maks_detik, b.istirahat_maks_detik);
        assert_eq!(dibaca.istirahat_bawaan_detik, b.istirahat_bawaan_detik);
        assert_eq!(KonfigurasiSehat::dari_baris(&[]), b);
        // boundaries are inclusive
        let tepi = KonfigurasiSehat::dari_baris(&[
            baris("akun_ambang_gagal_beruntun", serde_json::json!(100)),
            baris("akun_buka_dasar_detik", serde_json::json!(5)),
        ]);
        assert_eq!(
            (tepi.ambang_gagal_beruntun, tepi.buka_dasar_detik),
            (100, 5)
        );
    }

    /// Notes of the review of tasks 11-14: a read that never returns costs at most `BATAS_BACA`, the answer is the last known
    /// value (the defaults when there is none), and the failure is not cached.
    #[tokio::test]
    async fn bacaan_yang_tidak_kembali_dibatasi_dan_memakai_nilai_terakhir() {
        let cache = CacheKonfigurasiSehat::baru();
        let t0 = Instant::now();
        let macet =
            || std::future::pending::<Result<Vec<(String, serde_json::Value)>, sqlx::Error>>();
        // no value yet: the defaults, after the bound
        let mulai = Instant::now();
        assert_eq!(
            cache.baca_dengan(t0, macet()).await,
            KonfigurasiSehat::bawaan()
        );
        assert!(
            mulai.elapsed() < Duration::from_secs(5),
            "dibatasi: {:?}",
            mulai.elapsed()
        );
        // a good read is cached ...
        let baik = || async {
            Ok::<_, sqlx::Error>(vec![baris(
                "akun_ambang_gagal_beruntun",
                serde_json::json!(8),
            )])
        };
        assert_eq!(cache.baca_dengan(t0, baik()).await.ambang_gagal_beruntun, 8);
        // ... and once it is stale a stuck read gives that value again, not the defaults
        let nanti = t0 + Duration::from_secs(31);
        assert_eq!(
            cache
                .baca_dengan(nanti, macet())
                .await
                .ambang_gagal_beruntun,
            8
        );
        // the timeout was not cached: the next call reads again and sees the new value
        let baru = || async {
            Ok::<_, sqlx::Error>(vec![baris(
                "akun_ambang_gagal_beruntun",
                serde_json::json!(9),
            )])
        };
        assert_eq!(
            cache.baca_dengan(nanti, baru()).await.ambang_gagal_beruntun,
            9
        );
    }

    #[test]
    fn jendela_cache_tiga_puluh_detik() {
        let t0 = Instant::now();
        assert!(segar(t0, t0));
        assert!(segar(t0, t0 + Duration::from_secs(29)));
        assert!(!segar(t0, t0 + Duration::from_secs(30)));
        assert!(!segar(t0, t0 + Duration::from_secs(300)));
    }
}
