//! `KuotaStore`: the one Rust door to the quota scripts (SHAA-195, addendum
//! D1.7, ADR-0001 rev 15 section 5 and 5a).
//!
//! Callers (webserver sync path, dispatcher, worker, reconciler) never build
//! `KEYS`/`ARGV` or read a raw script reply. They call a method here and get a
//! typed answer. Three rules live in this file and nowhere else:
//!
//! - **`belum_siap` is mapped once.** Every script answers `belum_siap` when
//!   `pr:siap` does not match the caller's `run_id`. [`GalatStore::BelumSiap`]
//!   is the single representation of that; callers treat it as "Redis is not
//!   available" (sync and intake 503 `layanan_tidak_tersedia`, dispatcher stops).
//!   A transport error is [`GalatStore::Redis`], with the same meaning. There
//!   is no path that turns either into "quota available" (M-02).
//! - **`run_id` follows reconnects.** The store holds the `run_id` it last read
//!   from `INFO server`. After a `belum_siap` it reads it again, so once the
//!   controller has rebuilt Redis (and written `pr:siap` for the live `run_id`)
//!   the next call succeeds without restarting the process.
//! - **`slot_kedaluwarsa` means do not call the upstream.** See
//!   [`HasilTambah::SlotKedaluwarsa`].
//!
//! **Topology: one non-cluster Redis** (review 370c692, non-blocking 5). The
//! deployment config carries a single `host:port` (`RedisConfig`), compose runs
//! one `redis` service, and addendum D1.7 states the assumption. Per-pool keys
//! carry a `{pool}` hash tag, but `pr:siap` (`KEYS[1]` of every script) and
//! `pr:rebuild` are global, so a script touching `pr:siap` and a pool key would
//! raise `CROSSSLOT` on Redis Cluster. If ORG's managed Redis turns out to be a
//! cluster, ADR-0001 is reopened before the PoC (section 5a.2 point 5); there
//! is no silent fallback.
//!
//! Period and bucket arguments come from the caller, computed once from
//! `requested_at` (section 5a.1 point 1d); this module never reads a clock.

use std::future::Future;
use std::sync::{Arc, RwLock};

use chrono::{DateTime, Utc};
use redis::aio::ConnectionLike;
use redis::{Script, Value};

use super::metrik::{self, Komponen};
use super::pemulihan::{
    JendelaRate, KUNCI_SIAP, baca_run_id, kunci_anggaran, kunci_antre, kunci_antre_dp,
    kunci_attempts, kunci_ember, kunci_retry, kunci_rl, kunci_sehat, kunci_slot, kunci_slot_sumber,
    kunci_tolak, member_slot, nomor_ember_absolut, periksa_pool,
};
use super::periode::{DETIK_EMBER, JUMLAH_EMBER_HARIAN};
use super::rencana::{Sumber, SumberDana};
use crate::rute::sehat::{HasilSehat, KeadaanAkun, KonfigurasiSehat, StatusSehat, TransisiSehat};

const SKRIP_INTAKE: &str = include_str!("lua/rakitan/kuota_intake.lua");
const SKRIP_INTAKE_ALOKASI: &str = include_str!("lua/rakitan/kuota_intake_alokasi.lua");
const SKRIP_TOKEN: &str = include_str!("lua/rakitan/kuota_ambil_token.lua");
const SKRIP_TOKEN_ALOKASI: &str = include_str!("lua/rakitan/kuota_ambil_token_alokasi.lua");
const SKRIP_KLAIM: &str = include_str!("lua/rakitan/slot_klaim.lua");
const SKRIP_LEPAS: &str = include_str!("lua/rakitan/slot_lepas.lua");
const SKRIP_TAMBAH: &str = include_str!("lua/rakitan/attempts_tambah.lua");
const SKRIP_BACA: &str = include_str!("lua/rakitan/kuota_baca.lua");
const SKRIP_TOLAK: &str = include_str!("lua/rakitan/penolakan_ambil.lua");
const SKRIP_ANTRE: &str = include_str!("lua/rakitan/antre_ubah.lua");
const SKRIP_SEHAT: &str = include_str!("lua/rakitan/sehat_catat.lua");
const SKRIP_INTAKE_RUTE: &str = include_str!("lua/rakitan/kuota_intake_rute.lua");
const SKRIP_TOKEN_RUTE: &str = include_str!("lua/rakitan/kuota_ambil_token_rute.lua");

/// Why a store call produced no decision. Every variant means "do not let the
/// request through on the strength of Redis".
#[derive(Debug, thiserror::Error)]
pub enum GalatStore {
    /// `pr:siap` does not match this process's `run_id`: Redis restarted or a
    /// replica was promoted and has not been rebuilt yet (section 5a.2).
    #[error("Redis belum siap (pr:siap tidak cocok dengan run_id); menunggu rebuild")]
    BelumSiap,
    #[error("Redis tidak dapat dihubungi atau menolak perintah: {0}")]
    Redis(#[from] redis::RedisError),
    /// A script rejected its arguments. This is a caller or configuration bug,
    /// never a quota decision.
    #[error("skrip menolak argumen: {0}")]
    Skrip(String),
    #[error("jawaban skrip tidak terduga: {0}")]
    JawabanTakTerduga(String),
    #[error("{0}")]
    ArgumenTidakSah(String),
}

/// How `terpakai` is counted (section 5a.1 point 1a).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeJendela {
    /// Rolling 24 hours of 10-minute buckets (default).
    Bergulir,
    /// Counter of the current period.
    Kalender,
}

impl ModeJendela {
    fn sebagai_arg(self) -> &'static str {
        match self {
            Self::Bergulir => "bergulir",
            Self::Kalender => "kalender",
        }
    }
}

/// What every quota call needs to know about one attempt. `periode_mulai` and
/// `requested_at` come from [`super::periode_untuk`] and the log row; this type
/// is how they reach Redis without a script reading the clock.
#[derive(Debug, Clone)]
pub struct KonteksKuota {
    pub pool_id: String,
    pub periode_mulai: DateTime<Utc>,
    pub requested_at: DateTime<Utc>,
    pub mode: ModeJendela,
    /// `floor(kuota_harian * (1 - margin))`, greater than zero.
    pub kuota_efektif: i64,
}

/// One request for a dispatch/sync token (`kuota_ambil_token.lua`).
#[derive(Debug, Clone)]
pub struct PermintaanToken {
    pub request_id: String,
    /// `attempt_count` of this attempt after the `dispatched -> in_flight` CAS.
    pub nomor_percobaan: i64,
    pub sync: bool,
    pub maks_konkurensi: i64,
    pub ttl_slot_mikro: i64,
    /// `retry_rasio` of the pool, `0..=1` (ADR-0001 rev 15 section 5a.3,
    /// default 0.10). A retry (`nomor_percobaan > 1`) gets a token only while
    /// `retry_jendela < max(retry_min, rasio_retry * percobaan_jendela)` over
    /// the last hour. There is no "no budget" value: 0 and 0 means no retry.
    pub rasio_retry: f64,
    /// `retry_min_per_jam` of the pool, at least 0 (default 20).
    pub retry_min: i64,
    pub porsi_sync: f64,
    pub jendela_rate: Vec<JendelaRate>,
}

/// Intake decision (K-12).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HasilIntake {
    Lolos {
        terpakai: i64,
        antre: i64,
    },
    /// `terpakai >= kuota_efektif`: 429 `kuota_habis`.
    KuotaHabis {
        terpakai: i64,
        antre: i64,
    },
    /// `terpakai + antre >= kuota_efektif`: 429, a different code for metrics.
    AntreanPenuh {
        terpakai: i64,
        antre: i64,
    },
    /// The account's breaker is open until `now + tunggu_mikro` (ADR-0014 D4 butir 4). Only
    /// [`KuotaStore::intake_rute`] answers this, so a single-route pool never sees it. Nothing was counted: `antre` is
    /// untouched. Sync treats it as a health refusal; async only as a hint about where to book (D7 butir 1).
    AkunTerbuka {
        tunggu_mikro: i64,
    },
}

/// Intake input for a route that has an allocation (ADR-0006 rev 1 section 10,
/// spec `f1-prioritas-alokasi` AC-8).
///
/// `ruang_intake` is [`crate::kuota::rencana::ruang_intake`], a pure estimate
/// computed by the caller from the budget plan; the script compares it with
/// the route's own queue. The atomic enforcement stays in dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntakeAlokasi {
    /// Route (`downstream_pool_id`) whose queue is counted in
    /// `pr:antre:dp:{<pool>}:<d>`.
    pub downstream_pool_id: i64,
    /// Room of that route right now, `>= 0`.
    pub ruang_intake: i64,
}

/// Numbers every token reply carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusToken {
    pub terpakai: i64,
    pub slot_aktif: i64,
    /// Slots the script cleaned because their TTL passed; feeds
    /// `poolrouter_slot_kedaluwarsa_total` (section 5a.1 point 6).
    pub kedaluwarsa: i64,
    pub tunggu_mikro: i64,
    pub isi: i64,
    pub isi_porsi: i64,
}

/// The M-02 gate. Only [`HasilToken::Diberikan`] allows an attempt to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HasilToken {
    Diberikan(StatusToken),
    KuotaHabis(StatusToken),
    KonkurensiPenuh(StatusToken),
    RetryBudgetHabis(StatusToken),
    PorsiSyncHabis(StatusToken),
    RateLimit(StatusToken),
    /// The member already holds a slot: a caller bug, refused (fail-closed).
    SlotGanda(StatusToken),
    /// Every source of `urutan_sumber` is out of room (AC-6). `tunggu_mikro`
    /// is the budget's own recovery time.
    AnggaranHabis(StatusToken),
    /// The account rests, its breaker is open, or its half-open probe is running (ADR-0014 D4 butir 2).
    /// `tunggu_mikro` is the time until the account can be tried again. Only [`KuotaStore::ambil_token_rute`] answers
    /// this, so a single-route pool never sees it; no TAT, slot or counter was touched.
    AkunIstirahat(StatusToken),
}

impl HasilToken {
    /// Whether the caller may start the attempt.
    pub fn diberikan(&self) -> bool {
        matches!(self, Self::Diberikan(_))
    }

    /// `Retry-After` seconds for the rate-shaped refusals (at least 1,
    /// section 5a.7). `None` for refusals whose recovery time is not known.
    pub fn retry_after_detik(&self) -> Option<u64> {
        match self {
            Self::RateLimit(s)
            | Self::PorsiSyncHabis(s)
            | Self::AnggaranHabis(s)
            | Self::AkunIstirahat(s) => Some(detik_naik(s.tunggu_mikro)),
            _ => None,
        }
    }
}

/// The reply of the `_rute` token script: the usual decision plus whether this grant is the account's half-open probe
/// (ADR-0014 D4 butir 3). `probe` is only ever true together with [`HasilToken::Diberikan`]; its outcome must reach
/// `catat_sehat` with the same member, or the probe slot is all that frees the account again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HasilTokenRute {
    pub hasil: HasilToken,
    pub probe: bool,
}

/// `slot_klaim.lua` outcome (async worker, before the CAS to `in_flight`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HasilKlaim {
    Diperpanjang {
        skor_lama: i64,
        antre: i64,
        sumber: Option<Sumber>,
    },
    /// The slot was never reserved.
    SlotTidakAda,
    /// The slot's score passed. The worker acks without writing or calling; the
    /// reconciler returns the request to `queued` (D1.3).
    SlotKedaluwarsa,
}

/// `attempts_tambah.lua` outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HasilTambah {
    Dicatat {
        attempts: i64,
        terpakai: i64,
        kuota: i64,
    },
    /// Counted, but `terpakai` passed `kuota`: the safety-net alarm. The attempt
    /// is still recorded; the caller raises the alarm metric.
    DicatatTerlampaui {
        attempts: i64,
        terpakai: i64,
        kuota: i64,
    },
    /// The slot is gone (TTL passed). Nothing was counted.
    ///
    /// **The caller must NOT call the upstream.** The attempt has no slot, so
    /// it is not covered by the quota gate. Close the log row as
    /// `tidak_diketahui` and count `poolrouter_slot_kedaluwarsa_total` (D1.4).
    SlotKedaluwarsa { attempts: i64 },
}

impl HasilTambah {
    /// Whether the upstream may be called now.
    pub fn boleh_memanggil_upstream(&self) -> bool {
        !matches!(self, Self::SlotKedaluwarsa { .. })
    }
}

/// `kuota_baca.lua` outcome (read-only; quota panel and 429 `Retry-After`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bacaan {
    pub terpakai: i64,
    pub attempts: i64,
    pub slot_aktif: i64,
    /// Only filled in `bergulir` mode; 0 otherwise (calendar mode computes it
    /// from the period end).
    pub retry_after_detik: u64,
}

/// Who releases a slot, for the caller's audit log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsalLepas {
    Kas,
    Dispatcher,
    Reconciler,
}

impl AsalLepas {
    fn sebagai_arg(self) -> &'static str {
        match self {
            Self::Kas => "kas",
            Self::Dispatcher => "dispatcher",
            Self::Reconciler => "reconciler",
        }
    }
}

/// Rejection limiter outcome (ADR-0002 rev 5 D6, contract L-01..L-08).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HasilPenolakan {
    /// A token was taken; answer the rejection as usual.
    Lolos { sisa_token: i64 },
    /// Bucket empty: answer 429 `penolakan_berlebih` with no `request` row.
    Dibatasi { tunggu_mikro: i64 },
}

impl HasilPenolakan {
    /// `Retry-After` seconds for [`HasilPenolakan::Dibatasi`] (at least 1).
    pub fn retry_after_detik(&self) -> Option<u64> {
        match self {
            Self::Dibatasi { tunggu_mikro } => Some(detik_naik(*tunggu_mikro)),
            Self::Lolos { .. } => None,
        }
    }
}

/// Microseconds to whole seconds, rounded up, at least 1 (section 5a.7).
pub fn detik_naik(mikro: i64) -> u64 {
    let mikro = mikro.max(0) as u64;
    mikro.div_ceil(1_000_000).max(1)
}

/// Rejection limiter defaults (L-03, L-04). Platform admin may change them per
/// client; the caller passes the configured values.
pub const BURST_PENOLAKAN: i64 = 20;
pub const ISI_ULANG_PENOLAKAN_MIKRO: i64 = 1_000_000;

/// The quota operations, independent of how they are stored.
pub trait KuotaStore: Send + Sync {
    fn intake(
        &self,
        ctx: &KonteksKuota,
        sync: bool,
        client_id: &str,
    ) -> impl Future<Output = Result<HasilIntake, GalatStore>> + Send;

    /// [`Self::intake`] for an account in a downstream pool with two or more active routes (ADR-0014 D4 butir 4): an open
    /// breaker is refused first with [`HasilIntake::AkunTerbuka`] and no `antre` is raised; a rest does not refuse the intake.
    fn intake_rute(
        &self,
        ctx: &KonteksKuota,
        sync: bool,
        client_id: &str,
    ) -> impl Future<Output = Result<HasilIntake, GalatStore>> + Send;

    /// Intake of a route that has an allocation: the F0 gate first, then
    /// `antre_d >= ruang_intake` (AC-8). An accepted async request raises both
    /// `pr:antre:{<pool>}` and `pr:antre:dp:{<pool>}:<d>` in one EVAL.
    fn intake_alokasi(
        &self,
        ctx: &KonteksKuota,
        sync: bool,
        client_id: &str,
        alokasi: &IntakeAlokasi,
    ) -> impl Future<Output = Result<HasilIntake, GalatStore>> + Send;

    fn ambil_token(
        &self,
        ctx: &KonteksKuota,
        permintaan: &PermintaanToken,
    ) -> impl Future<Output = Result<HasilToken, GalatStore>> + Send;

    /// The M-02 gate of an account in a downstream pool with two or more active routes (ADR-0014 D4): the same gates as
    /// [`Self::ambil_token`], preceded by the account's health, and the half-open probe is recorded in the same EVAL as the
    /// grant. Without a health key it answers exactly what [`Self::ambil_token`] does. No budget stage (D12).
    fn ambil_token_rute(
        &self,
        ctx: &KonteksKuota,
        permintaan: &PermintaanToken,
    ) -> impl Future<Output = Result<HasilTokenRute, GalatStore>> + Send;

    /// Token of a route that has an allocation: the F0 gates exactly as
    /// [`Self::ambil_token`], then the budget stage (AC-6). `urutan` is
    /// [`super::rencana::urutan_sumber`]: the first source whose
    /// `u_x < a_x` wins, the slot records that source, and the reply is
    /// `anggaran_habis` when none has room.
    fn ambil_token_alokasi(
        &self,
        ctx: &KonteksKuota,
        permintaan: &PermintaanToken,
        urutan: &[SumberDana],
        downstream_pool_id: i64,
    ) -> impl Future<Output = Result<HasilToken, GalatStore>> + Send;

    fn klaim_slot(
        &self,
        pool_id: &str,
        request_id: &str,
        nomor_percobaan: i64,
        ttl_slot_mikro: i64,
        dari_antre: bool,
    ) -> impl Future<Output = Result<HasilKlaim, GalatStore>> + Send;

    fn tambah_attempts(
        &self,
        ctx: &KonteksKuota,
        request_id: &str,
        nomor_percobaan: i64,
    ) -> impl Future<Output = Result<HasilTambah, GalatStore>> + Send;

    /// [`Self::tambah_attempts`] for a route with an allocation: the committed
    /// attempt is also charged to the slot's budget source (AC-6).
    fn tambah_attempts_alokasi(
        &self,
        ctx: &KonteksKuota,
        request_id: &str,
        nomor_percobaan: i64,
    ) -> impl Future<Output = Result<HasilTambah, GalatStore>> + Send;

    fn lepas_slot(
        &self,
        pool_id: &str,
        request_id: &str,
        nomor_percobaan: i64,
        asal: AsalLepas,
    ) -> impl Future<Output = Result<bool, GalatStore>> + Send;

    fn baca(&self, ctx: &KonteksKuota) -> impl Future<Output = Result<Bacaan, GalatStore>> + Send;

    /// Koreksi counter `antre` pool sebesar `delta` (`-1` atau `1`) sesudah
    /// commit PostgreSQL (AC-25, CW3). Tidak pernah di bawah 0; hasilnya nilai
    /// counter sesudah perubahan.
    fn ubah_antre(
        &self,
        pool_id: &str,
        delta: i64,
    ) -> impl Future<Output = Result<i64, GalatStore>> + Send;

    /// Take one token of the client's rejection bucket.
    fn ambil_token_penolakan(
        &self,
        client_id: &str,
        isi_ulang_mikro: i64,
        burst: i64,
    ) -> impl Future<Output = Result<HasilPenolakan, GalatStore>> + Send;

    /// Records what one returned call means for the account's health (ADR-0014 D3, `sehat_catat.lua`). `member` is the
    /// call's slot member `<request_id>:<nomor>`: it tells the script whether the call was the half-open probe.
    /// `jitter_permil` is 800..=1200, drawn from the CSPRNG by the caller. `Some` is the transition the call caused.
    fn catat_sehat(
        &self,
        pool_id: &str,
        member: &str,
        hasil: &HasilSehat,
        konf: &KonfigurasiSehat,
        jitter_permil: u32,
    ) -> impl Future<Output = Result<Option<TransisiSehat>, GalatStore>> + Send;

    /// The stored health of the account. A missing key is a closed account. It does not check `pr:siap`: health is advice
    /// that can only refuse, and a flushed Redis already reads as closed.
    fn baca_sehat(
        &self,
        pool_id: &str,
    ) -> impl Future<Output = Result<StatusSehat, GalatStore>> + Send;

    /// Forgets the account's health, so its breaker starts afresh (a new secret override, ADR-0014 D2 butir 9).
    fn hapus_sehat(&self, pool_id: &str) -> impl Future<Output = Result<(), GalatStore>> + Send;
}

struct KumpulanSkrip {
    intake: Script,
    intake_alokasi: Script,
    token: Script,
    token_alokasi: Script,
    token_rute: Script,
    intake_rute: Script,
    klaim: Script,
    lepas: Script,
    tambah: Script,
    baca: Script,
    tolak: Script,
    antre: Script,
    sehat: Script,
}

impl KumpulanSkrip {
    fn baru() -> Self {
        Self {
            intake: Script::new(SKRIP_INTAKE),
            intake_alokasi: Script::new(SKRIP_INTAKE_ALOKASI),
            token: Script::new(SKRIP_TOKEN),
            token_alokasi: Script::new(SKRIP_TOKEN_ALOKASI),
            token_rute: Script::new(SKRIP_TOKEN_RUTE),
            intake_rute: Script::new(SKRIP_INTAKE_RUTE),
            klaim: Script::new(SKRIP_KLAIM),
            lepas: Script::new(SKRIP_LEPAS),
            tambah: Script::new(SKRIP_TAMBAH),
            baca: Script::new(SKRIP_BACA),
            tolak: Script::new(SKRIP_TOLAK),
            antre: Script::new(SKRIP_ANTRE),
            sehat: Script::new(SKRIP_SEHAT),
        }
    }
}

/// [`KuotaStore`] over Redis scripts. Cheap to clone; clones share the `run_id`.
pub struct KuotaRedis<C> {
    koneksi: C,
    skrip: Arc<KumpulanSkrip>,
    run_id: Arc<RwLock<String>>,
    komponen: Komponen,
}

impl<C: Clone> Clone for KuotaRedis<C> {
    fn clone(&self) -> Self {
        Self {
            koneksi: self.koneksi.clone(),
            skrip: Arc::clone(&self.skrip),
            run_id: Arc::clone(&self.run_id),
            komponen: self.komponen,
        }
    }
}

impl<C> KuotaRedis<C>
where
    C: ConnectionLike + Clone + Send + Sync,
{
    /// Connects the store to Redis and reads the live `run_id` once. It does not
    /// check `pr:siap`: a not-ready Redis simply answers `belum_siap`.
    pub async fn baru(mut koneksi: C) -> Result<Self, GalatStore> {
        let run_id = baca_run_id(&mut koneksi).await.map_err(galat_pemulihan)?;
        Ok(Self {
            koneksi,
            skrip: Arc::new(KumpulanSkrip::baru()),
            run_id: Arc::new(RwLock::new(run_id)),
            komponen: Komponen::default(),
        })
    }

    /// Which process this store reports as in the `komponen` label of its
    /// fail-closed metric.
    pub fn dengan_komponen(mut self, komponen: Komponen) -> Self {
        self.komponen = komponen;
        self
    }

    /// The `run_id` currently sent to the scripts.
    pub fn run_id(&self) -> String {
        self.run_id
            .read()
            .map(|r| r.clone())
            .unwrap_or_else(|racun| racun.into_inner().clone())
    }

    /// Reads `run_id` again from `INFO server`. Called on every `belum_siap` and
    /// available for a caller that reconnects.
    pub async fn segarkan_run_id(&self) -> Result<String, GalatStore> {
        let mut c = self.koneksi.clone();
        let baru = baca_run_id(&mut c).await.map_err(galat_pemulihan)?;
        match self.run_id.write() {
            Ok(mut r) => *r = baru.clone(),
            Err(racun) => *racun.into_inner() = baru.clone(),
        }
        Ok(baru)
    }

    /// Runs one script and returns its reply as typed values. `belum_siap` is
    /// turned into [`GalatStore::BelumSiap`] here, for every script.
    async fn jalankan(
        &self,
        skrip: &Script,
        kunci: Vec<String>,
        mut arg: Vec<String>,
    ) -> Result<Vec<Value>, GalatStore> {
        // ARGV[1] is always `run_id`.
        arg.insert(0, self.run_id());
        let mut c = self.koneksi.clone();
        let mut panggilan = skrip.prepare_invoke();
        for k in &kunci {
            panggilan.key(k);
        }
        for a in &arg {
            panggilan.arg(a);
        }
        let jawab: Vec<Value> = match panggilan.invoke_async(&mut c).await {
            Ok(j) => j,
            Err(e) => {
                metrik::redis_failclosed(self.komponen);
                return Err(e.into());
            }
        };
        match jawab.first().map(teks).transpose()?.as_deref() {
            Some("belum_siap") => {
                metrik::redis_failclosed(self.komponen);
                self.segarkan_run_id().await?;
                Err(GalatStore::BelumSiap)
            }
            Some(_) => Ok(jawab),
            None => Err(GalatStore::JawabanTakTerduga("jawaban kosong".into())),
        }
    }

    /// Shared body of both attempt counters; `alokasi` adds the budget keys
    /// (AC-6).
    async fn catat_attempts(
        &self,
        ctx: &KonteksKuota,
        request_id: &str,
        nomor_percobaan: i64,
        alokasi: bool,
    ) -> Result<HasilTambah, GalatStore> {
        periksa_ctx(ctx)?;
        let member = periksa_member(request_id, nomor_percobaan)?;
        let mut kunci = vec![
            KUNCI_SIAP.to_owned(),
            kunci_attempts(&ctx.pool_id, ctx.periode_mulai),
            kunci_ember(&ctx.pool_id),
            kunci_slot(&ctx.pool_id),
        ];
        let mut arg = vec![
            member,
            ctx.mode.sebagai_arg().to_owned(),
            ctx.kuota_efektif.to_string(),
            JUMLAH_EMBER_HARIAN.to_string(),
            no_ember(ctx).to_string(),
        ];
        if alokasi {
            kunci.push(kunci_anggaran(&ctx.pool_id));
            kunci.push(kunci_slot_sumber(&ctx.pool_id));
            // Route without a `slot_sumber` entry charges its own source.
            arg.push(ctx.pool_id.clone());
        }
        let j = self.jalankan(&self.skrip.tambah, kunci, arg).await?;
        let kode = teks(&j[0])?;
        let tiga = || -> Result<(i64, i64, i64), GalatStore> {
            Ok((angka(j.get(1))?, angka(j.get(2))?, angka(j.get(3))?))
        };
        match kode.as_str() {
            "ok" => {
                let (attempts, terpakai, kuota) = tiga()?;
                Ok(HasilTambah::Dicatat {
                    attempts,
                    terpakai,
                    kuota,
                })
            }
            "ok_terlampaui" => {
                let (attempts, terpakai, kuota) = tiga()?;
                Ok(HasilTambah::DicatatTerlampaui {
                    attempts,
                    terpakai,
                    kuota,
                })
            }
            "slot_kedaluwarsa" => {
                metrik::slot_kedaluwarsa(&ctx.pool_id, 1);
                Ok(HasilTambah::SlotKedaluwarsa {
                    attempts: angka(j.get(1))?,
                })
            }
            lain => Err(galat_skrip(lain)),
        }
    }
}

/// `sebab` of a transition, as a static string; a word the script does not write is an unexpected answer.
fn sebab_sehat(s: &str) -> Result<&'static str, GalatStore> {
    [
        "rate_limit",
        "kuota_provider",
        "auth",
        "gagal_beruntun",
        "probe_gagal",
        "probe_berhasil",
    ]
    .into_iter()
    .find(|t| *t == s)
    .ok_or_else(|| GalatStore::JawabanTakTerduga(format!("sebab transisi tak dikenal: {s}")))
}

/// `a` (last reason) of the health hash, as a static string.
fn alasan_sehat(s: &str) -> Result<&'static str, GalatStore> {
    ["rate_limit", "kuota_provider", "auth", "gagal_sementara"]
        .into_iter()
        .find(|t| *t == s)
        .ok_or_else(|| GalatStore::JawabanTakTerduga(format!("alasan sehat tak dikenal: {s}")))
}

fn keadaan_sehat(s: &str) -> Result<KeadaanAkun, GalatStore> {
    KeadaanAkun::dari_kolom(s)
        .ok_or_else(|| GalatStore::JawabanTakTerduga(format!("keadaan sehat tak dikenal: {s}")))
}

fn galat_pemulihan(g: super::pemulihan::GalatPemulihan) -> GalatStore {
    match g {
        super::pemulihan::GalatPemulihan::Redis(e) => GalatStore::Redis(e),
        lain => GalatStore::JawabanTakTerduga(lain.to_string()),
    }
}

fn teks(v: &Value) -> Result<String, GalatStore> {
    match v {
        Value::BulkString(b) => Ok(String::from_utf8_lossy(b).into_owned()),
        Value::SimpleString(s) => Ok(s.clone()),
        lain => Err(GalatStore::JawabanTakTerduga(format!(
            "bukan teks: {lain:?}"
        ))),
    }
}

fn angka(v: Option<&Value>) -> Result<i64, GalatStore> {
    match v {
        Some(Value::Int(i)) => Ok(*i),
        Some(lain @ (Value::BulkString(_) | Value::SimpleString(_))) => teks(lain)?
            .parse()
            .map_err(|_| GalatStore::JawabanTakTerduga("bukan angka".into())),
        lain => Err(GalatStore::JawabanTakTerduga(format!(
            "bukan angka: {lain:?}"
        ))),
    }
}

/// KEYS and ARGV of the F0 token shape, shared by both token scripts. The
/// alokasi script appends the budget keys and `urutan_sumber` (AC-6).
fn bentuk_token(
    ctx: &KonteksKuota,
    p: &PermintaanToken,
) -> Result<(Vec<String>, Vec<String>), GalatStore> {
    periksa_ctx(ctx)?;
    periksa_member(&p.request_id, p.nomor_percobaan)?;
    if p.jendela_rate.is_empty() {
        return Err(GalatStore::ArgumenTidakSah(
            "paling sedikit satu jendela rate".into(),
        ));
    }
    let mut kunci = vec![
        KUNCI_SIAP.to_owned(),
        kunci_attempts(&ctx.pool_id, ctx.periode_mulai),
        kunci_ember(&ctx.pool_id),
        kunci_slot(&ctx.pool_id),
        kunci_retry(&ctx.pool_id),
    ];
    for j in &p.jendela_rate {
        kunci.push(kunci_rl(&ctx.pool_id, &j.jenis, false));
        kunci.push(kunci_rl(&ctx.pool_id, &j.jenis, true));
    }
    let mut arg = vec![
        p.request_id.clone(),
        p.nomor_percobaan.to_string(),
        ctx.mode.sebagai_arg().to_owned(),
        if p.sync { "1" } else { "0" }.to_owned(),
        ctx.kuota_efektif.to_string(),
        JUMLAH_EMBER_HARIAN.to_string(),
        no_ember(ctx).to_string(),
        p.maks_konkurensi.to_string(),
        p.ttl_slot_mikro.to_string(),
        p.rasio_retry.to_string(),
        p.retry_min.to_string(),
        p.porsi_sync.to_string(),
        p.jendela_rate.len().to_string(),
    ];
    for j in &p.jendela_rate {
        arg.push(j.t_mikro.to_string());
        arg.push(j.burst.to_string());
    }
    Ok((kunci, arg))
}

/// Reply shape shared by both token scripts (F0 and allocated).
fn hasil_token(
    j: &[Value],
    pool_id: &str,
    downstream_pool_id: i64,
) -> Result<HasilToken, GalatStore> {
    let kode = teks(&j[0])?;
    let terpilih = if j.len() > 7 { teks(&j[7]).ok() } else { None };
    let status = || -> Result<StatusToken, GalatStore> {
        Ok(StatusToken {
            terpakai: angka(j.get(1))?,
            slot_aktif: angka(j.get(2))?,
            kedaluwarsa: angka(j.get(3))?,
            tunggu_mikro: angka(j.get(4))?,
            isi: angka(j.get(5))?,
            isi_porsi: angka(j.get(6))?,
        })
    };
    // Slots the script cleaned by TTL, whatever the decision was.
    if let Ok(st) = status() {
        metrik::slot_kedaluwarsa(pool_id, st.kedaluwarsa.max(0) as u64);
    }
    if kode == "retry_budget_habis" {
        metrik::retry_budget_habis(pool_id);
    }
    // Track loan counter when token is granted from a non-self source (AC-10).
    if kode == "ok"
        && let Some(sumber_txt) = terpilih
        && sumber_txt != pool_id
    {
        metrik::pinjaman_total(pool_id, &sumber_txt, downstream_pool_id);
    }
    match kode.as_str() {
        "ok" => Ok(HasilToken::Diberikan(status()?)),
        "kuota_habis" => Ok(HasilToken::KuotaHabis(status()?)),
        "konkurensi_penuh" => Ok(HasilToken::KonkurensiPenuh(status()?)),
        "retry_budget_habis" => Ok(HasilToken::RetryBudgetHabis(status()?)),
        "porsi_sync_habis" => Ok(HasilToken::PorsiSyncHabis(status()?)),
        "rate_limit" => Ok(HasilToken::RateLimit(status()?)),
        "slot_ganda" => Ok(HasilToken::SlotGanda(status()?)),
        "anggaran_habis" => Ok(HasilToken::AnggaranHabis(status()?)),
        "akun_istirahat" => Ok(HasilToken::AkunIstirahat(status()?)),
        lain => Err(galat_skrip(lain)),
    }
}

/// Reply of the `_rute` token script: the shape of [`hasil_token`] plus an optional eighth element, `1` when the grant is
/// the probe. The eighth element is cut off before `hasil_token`, which reads it as a budget source.
fn hasil_token_rute(j: &[Value], pool_id: &str) -> Result<HasilTokenRute, GalatStore> {
    let probe = match j.get(7) {
        None => false,
        Some(v) => angka(Some(v))? == 1,
    };
    let hasil = hasil_token(&j[..j.len().min(7)], pool_id, 0)?;
    if probe && !hasil.diberikan() {
        return Err(GalatStore::JawabanTakTerduga(
            "penanda probe pada jawaban yang bukan pemberian token".into(),
        ));
    }
    Ok(HasilTokenRute { hasil, probe })
}

/// Text form of a budget source, the same one `transaction_log.sumber_anggaran`
/// stores: own reservation is the pool's id, unallocated is `sisa`, a loan is
/// the donor's id (AC-6, DQ-42).
fn teks_sumber(pool_id: &str, sumber: Sumber) -> String {
    match sumber {
        Sumber::Sendiri => pool_id.to_owned(),
        Sumber::Sisa => "sisa".to_owned(),
        Sumber::Pinjam { downstream_pool_id } => downstream_pool_id.to_string(),
    }
}

fn dari_teks_sumber(pool_id: &str, teks: &str) -> Option<Sumber> {
    if teks.is_empty() {
        return None;
    }
    if teks == "sisa" {
        return Some(Sumber::Sisa);
    }
    if teks == pool_id {
        return Some(Sumber::Sendiri);
    }
    teks.parse::<i64>()
        .ok()
        .map(|downstream_pool_id| Sumber::Pinjam { downstream_pool_id })
}

/// The error a script reports for bad arguments (any code that is not a
/// decision).
fn galat_skrip(kode: &str) -> GalatStore {
    GalatStore::Skrip(kode.to_owned())
}

fn periksa_id(nama: &str, nilai: &str) -> Result<(), GalatStore> {
    periksa_pool(nilai)
        .map_err(|_| GalatStore::ArgumenTidakSah(format!("{nama} {nilai:?} tidak sah")))
}

fn periksa_ctx(ctx: &KonteksKuota) -> Result<(), GalatStore> {
    periksa_id("pool_id", &ctx.pool_id)?;
    if ctx.kuota_efektif < 1 {
        return Err(GalatStore::ArgumenTidakSah(
            "kuota_efektif harus positif".into(),
        ));
    }
    Ok(())
}

fn periksa_member(request_id: &str, nomor: i64) -> Result<String, GalatStore> {
    if request_id.is_empty() || request_id.contains(':') || nomor < 1 {
        return Err(GalatStore::ArgumenTidakSah(format!(
            "request_id {request_id:?} atau nomor_percobaan {nomor} tidak sah"
        )));
    }
    Ok(member_slot(request_id, nomor))
}

fn no_ember(ctx: &KonteksKuota) -> i64 {
    nomor_ember_absolut(ctx.requested_at)
}

/// KEYS and ARGV of the F0 intake shape, shared by `intake` and `intake_rute` (which appends the health key).
fn bentuk_intake(
    ctx: &KonteksKuota,
    sync: bool,
    client_id: &str,
) -> Result<(Vec<String>, Vec<String>), GalatStore> {
    periksa_ctx(ctx)?;
    periksa_id("client_id", client_id)?;
    let kunci = vec![
        KUNCI_SIAP.to_owned(),
        kunci_attempts(&ctx.pool_id, ctx.periode_mulai),
        kunci_ember(&ctx.pool_id),
        kunci_antre(&ctx.pool_id),
    ];
    let arg = vec![
        ctx.mode.sebagai_arg().to_owned(),
        if sync { "1" } else { "0" }.to_owned(),
        client_id.to_owned(),
        ctx.kuota_efektif.to_string(),
        JUMLAH_EMBER_HARIAN.to_string(),
        no_ember(ctx).to_string(),
    ];
    Ok((kunci, arg))
}

/// The shared reply shape of both intake scripts (F0 and allocated).
fn hasil_intake(j: &[Value]) -> Result<HasilIntake, GalatStore> {
    let kode = teks(&j[0])?;
    let terpakai = angka(j.get(1));
    let antre = angka(j.get(2));
    match kode.as_str() {
        "lolos" => Ok(HasilIntake::Lolos {
            terpakai: terpakai?,
            antre: antre?,
        }),
        "kuota_habis" => Ok(HasilIntake::KuotaHabis {
            terpakai: terpakai?,
            antre: antre?,
        }),
        "antrean_penuh" => Ok(HasilIntake::AntreanPenuh {
            terpakai: terpakai?,
            antre: antre?,
        }),
        // `akun_terbuka` carries its wait in the slot that `terpakai` has in the other replies.
        "akun_terbuka" => Ok(HasilIntake::AkunTerbuka {
            tunggu_mikro: terpakai?,
        }),
        lain => Err(galat_skrip(lain)),
    }
}

impl<C> KuotaStore for KuotaRedis<C>
where
    C: ConnectionLike + Clone + Send + Sync,
{
    async fn intake(
        &self,
        ctx: &KonteksKuota,
        sync: bool,
        client_id: &str,
    ) -> Result<HasilIntake, GalatStore> {
        let (kunci, arg) = bentuk_intake(ctx, sync, client_id)?;
        let j = self.jalankan(&self.skrip.intake, kunci, arg).await?;
        hasil_intake(&j)
    }

    async fn intake_rute(
        &self,
        ctx: &KonteksKuota,
        sync: bool,
        client_id: &str,
    ) -> Result<HasilIntake, GalatStore> {
        let (mut kunci, arg) = bentuk_intake(ctx, sync, client_id)?;
        kunci.push(kunci_sehat(&ctx.pool_id));
        let j = self.jalankan(&self.skrip.intake_rute, kunci, arg).await?;
        hasil_intake(&j)
    }

    async fn intake_alokasi(
        &self,
        ctx: &KonteksKuota,
        sync: bool,
        client_id: &str,
        alokasi: &IntakeAlokasi,
    ) -> Result<HasilIntake, GalatStore> {
        periksa_ctx(ctx)?;
        periksa_id("client_id", client_id)?;
        if alokasi.downstream_pool_id < 1 || alokasi.ruang_intake < 0 {
            return Err(GalatStore::ArgumenTidakSah(
                "downstream_pool_id harus >= 1 dan ruang_intake >= 0".into(),
            ));
        }
        let kunci = vec![
            KUNCI_SIAP.to_owned(),
            kunci_attempts(&ctx.pool_id, ctx.periode_mulai),
            kunci_ember(&ctx.pool_id),
            kunci_antre(&ctx.pool_id),
            kunci_antre_dp(&ctx.pool_id, alokasi.downstream_pool_id),
        ];
        let arg = vec![
            ctx.mode.sebagai_arg().to_owned(),
            if sync { "1" } else { "0" }.to_owned(),
            client_id.to_owned(),
            ctx.kuota_efektif.to_string(),
            JUMLAH_EMBER_HARIAN.to_string(),
            no_ember(ctx).to_string(),
            alokasi.ruang_intake.to_string(),
        ];
        let j = self
            .jalankan(&self.skrip.intake_alokasi, kunci, arg)
            .await?;
        hasil_intake(&j)
    }

    async fn ambil_token(
        &self,
        ctx: &KonteksKuota,
        p: &PermintaanToken,
    ) -> Result<HasilToken, GalatStore> {
        let (kunci, arg) = bentuk_token(ctx, p)?;
        let j = self.jalankan(&self.skrip.token, kunci, arg).await?;
        hasil_token(&j, &ctx.pool_id, 0)
    }

    async fn ambil_token_rute(
        &self,
        ctx: &KonteksKuota,
        p: &PermintaanToken,
    ) -> Result<HasilTokenRute, GalatStore> {
        let (mut kunci, arg) = bentuk_token(ctx, p)?;
        // The health key follows the window keys, so the F0 KEYS and ARGV shape does not shift.
        kunci.push(kunci_sehat(&ctx.pool_id));
        let j = self.jalankan(&self.skrip.token_rute, kunci, arg).await?;
        hasil_token_rute(&j, &ctx.pool_id)
    }

    async fn ambil_token_alokasi(
        &self,
        ctx: &KonteksKuota,
        p: &PermintaanToken,
        urutan: &[SumberDana],
        downstream_pool_id: i64,
    ) -> Result<HasilToken, GalatStore> {
        if urutan.is_empty() {
            return Err(GalatStore::ArgumenTidakSah("urutan sumber kosong".into()));
        }
        let (mut kunci, mut arg) = bentuk_token(ctx, p)?;
        kunci.push(kunci_anggaran(&ctx.pool_id));
        kunci.push(kunci_slot_sumber(&ctx.pool_id));
        arg.push(urutan.len().to_string());
        for s in urutan {
            arg.push(teks_sumber(&ctx.pool_id, s.sumber));
            arg.push(s.ruang.to_string());
        }
        arg.push(DETIK_EMBER.to_string());
        let j = self.jalankan(&self.skrip.token_alokasi, kunci, arg).await?;
        let result = hasil_token(&j, &ctx.pool_id, downstream_pool_id)?;
        Ok(result)
    }

    async fn klaim_slot(
        &self,
        pool_id: &str,
        request_id: &str,
        nomor_percobaan: i64,
        ttl_slot_mikro: i64,
        dari_antre: bool,
    ) -> Result<HasilKlaim, GalatStore> {
        periksa_id("pool_id", pool_id)?;
        let member = periksa_member(request_id, nomor_percobaan)?;
        let kunci = vec![
            KUNCI_SIAP.to_owned(),
            kunci_slot(pool_id),
            kunci_antre(pool_id),
            kunci_slot_sumber(pool_id),
        ];
        let arg = vec![
            member,
            ttl_slot_mikro.to_string(),
            if dari_antre { "1" } else { "0" }.to_owned(),
        ];
        let j = self.jalankan(&self.skrip.klaim, kunci, arg).await?;
        match teks(&j[0])?.as_str() {
            "ok" => Ok(HasilKlaim::Diperpanjang {
                skor_lama: angka(j.get(1))?,
                antre: angka(j.get(2))?,
                sumber: j
                    .get(3)
                    .and_then(|v| teks(v).ok())
                    .and_then(|s| dari_teks_sumber(pool_id, &s)),
            }),
            "slot_tidak_ada" => Ok(HasilKlaim::SlotTidakAda),
            "slot_kedaluwarsa" => Ok(HasilKlaim::SlotKedaluwarsa),
            lain => Err(galat_skrip(lain)),
        }
    }

    async fn tambah_attempts(
        &self,
        ctx: &KonteksKuota,
        request_id: &str,
        nomor_percobaan: i64,
    ) -> Result<HasilTambah, GalatStore> {
        self.catat_attempts(ctx, request_id, nomor_percobaan, false)
            .await
    }

    async fn tambah_attempts_alokasi(
        &self,
        ctx: &KonteksKuota,
        request_id: &str,
        nomor_percobaan: i64,
    ) -> Result<HasilTambah, GalatStore> {
        self.catat_attempts(ctx, request_id, nomor_percobaan, true)
            .await
    }
    async fn lepas_slot(
        &self,
        pool_id: &str,
        request_id: &str,
        nomor_percobaan: i64,
        asal: AsalLepas,
    ) -> Result<bool, GalatStore> {
        periksa_id("pool_id", pool_id)?;
        let member = periksa_member(request_id, nomor_percobaan)?;
        let kunci = vec![
            KUNCI_SIAP.to_owned(),
            kunci_slot(pool_id),
            kunci_slot_sumber(pool_id),
        ];
        let arg = vec![member, asal.sebagai_arg().to_owned()];
        let j = self.jalankan(&self.skrip.lepas, kunci, arg).await?;
        match teks(&j[0])?.as_str() {
            "ok" => Ok(angka(j.get(1))? > 0),
            lain => Err(galat_skrip(lain)),
        }
    }

    async fn ubah_antre(&self, pool_id: &str, delta: i64) -> Result<i64, GalatStore> {
        periksa_id("pool_id", pool_id)?;
        if delta != -1 && delta != 1 {
            return Err(GalatStore::ArgumenTidakSah(format!(
                "delta antre {delta} tidak sah; hanya -1 atau 1"
            )));
        }
        let kunci = vec![KUNCI_SIAP.to_owned(), kunci_antre(pool_id)];
        let arg = vec![delta.to_string()];
        let j = self.jalankan(&self.skrip.antre, kunci, arg).await?;
        match teks(&j[0])?.as_str() {
            "ok" => angka(j.get(1)),
            lain => Err(galat_skrip(lain)),
        }
    }

    async fn baca(&self, ctx: &KonteksKuota) -> Result<Bacaan, GalatStore> {
        periksa_ctx(ctx)?;
        let kunci = vec![
            KUNCI_SIAP.to_owned(),
            kunci_attempts(&ctx.pool_id, ctx.periode_mulai),
            kunci_ember(&ctx.pool_id),
            kunci_slot(&ctx.pool_id),
        ];
        let arg = vec![
            ctx.mode.sebagai_arg().to_owned(),
            ctx.kuota_efektif.to_string(),
            JUMLAH_EMBER_HARIAN.to_string(),
            no_ember(ctx).to_string(),
        ];
        let j = self.jalankan(&self.skrip.baca, kunci, arg).await?;
        match teks(&j[0])?.as_str() {
            "ok" => {
                let bacaan = Bacaan {
                    terpakai: angka(j.get(1))?,
                    attempts: angka(j.get(2))?,
                    slot_aktif: angka(j.get(3))?,
                    retry_after_detik: angka(j.get(4))?.max(0) as u64,
                };
                metrik::kuota_dibaca(&ctx.pool_id, bacaan.terpakai, ctx.kuota_efektif);
                Ok(bacaan)
            }
            lain => Err(galat_skrip(lain)),
        }
    }

    async fn ambil_token_penolakan(
        &self,
        client_id: &str,
        isi_ulang_mikro: i64,
        burst: i64,
    ) -> Result<HasilPenolakan, GalatStore> {
        periksa_id("client_id", client_id)?;
        let kunci = vec![KUNCI_SIAP.to_owned(), kunci_tolak(client_id)];
        let arg = vec![isi_ulang_mikro.to_string(), burst.to_string()];
        let j = self.jalankan(&self.skrip.tolak, kunci, arg).await?;
        match teks(&j[0])?.as_str() {
            "lolos" => {
                let sisa_token = angka(j.get(1))?;
                metrik::limiter_token(client_id, sisa_token);
                Ok(HasilPenolakan::Lolos { sisa_token })
            }
            "dibatasi" => {
                metrik::limiter_token(client_id, 0);
                Ok(HasilPenolakan::Dibatasi {
                    tunggu_mikro: angka(j.get(1))?,
                })
            }
            lain => Err(galat_skrip(lain)),
        }
    }

    async fn catat_sehat(
        &self,
        pool_id: &str,
        member: &str,
        hasil: &HasilSehat,
        konf: &KonfigurasiSehat,
        jitter_permil: u32,
    ) -> Result<Option<TransisiSehat>, GalatStore> {
        periksa_id("pool_id", pool_id)?;
        if member.is_empty() {
            return Err(GalatStore::ArgumenTidakSah("member kosong".into()));
        }
        if !(800..=1200).contains(&jitter_permil) {
            return Err(GalatStore::ArgumenTidakSah(format!(
                "jitter {jitter_permil} di luar 800..=1200"
            )));
        }
        if !konf.sah() {
            return Err(GalatStore::ArgumenTidakSah(
                "setiap nilai konfigurasi sehat harus >= 1".into(),
            ));
        }
        let kunci = vec![KUNCI_SIAP.to_owned(), kunci_sehat(pool_id)];
        let mut arg = vec![
            member.to_owned(),
            hasil.kode_skrip().to_owned(),
            hasil.retry_after_detik().to_string(),
        ];
        arg.extend(konf.sebagai_arg().iter().map(u32::to_string));
        arg.push(jitter_permil.to_string());
        let j = self.jalankan(&self.skrip.sehat, kunci, arg).await?;
        match teks(&j[0])?.as_str() {
            "ok" => match (j.get(1), j.get(2)) {
                (None, _) => Ok(None),
                (Some(ke), Some(sebab)) => Ok(Some(TransisiSehat {
                    ke: keadaan_sehat(&teks(ke)?)?,
                    sebab: sebab_sehat(&teks(sebab)?)?,
                })),
                (Some(_), None) => {
                    Err(GalatStore::JawabanTakTerduga("transisi tanpa sebab".into()))
                }
            },
            lain => Err(galat_skrip(lain)),
        }
    }

    async fn baca_sehat(&self, pool_id: &str) -> Result<StatusSehat, GalatStore> {
        periksa_id("pool_id", pool_id)?;
        let mut c = self.koneksi.clone();
        let medan: Vec<Option<String>> = redis::cmd("HMGET")
            .arg(kunci_sehat(pool_id))
            .arg(&["k", "s", "g", "a"])
            .query_async(&mut c)
            .await
            .map_err(|e| {
                metrik::redis_failclosed(self.komponen);
                GalatStore::from(e)
            })?;
        let medan = |i: usize| medan.get(i).and_then(|v| v.as_deref());
        let angka_medan = |nama: &str, v: Option<&str>| -> Result<Option<i64>, GalatStore> {
            v.map(|t| {
                t.parse::<i64>()
                    .map_err(|_| GalatStore::JawabanTakTerduga(format!("medan {nama} bukan angka")))
            })
            .transpose()
        };
        // The Lua gate treats an unknown state as closed, so a read that only reports must not turn the same hash into an
        // error: it says closed and warns (a hash written by a newer or damaged writer, never by this code).
        let keadaan_dikenal = medan(0).map(keadaan_sehat).transpose();
        let (keadaan, dikenal) = match keadaan_dikenal {
            Ok(k) => (k.unwrap_or(KeadaanAkun::Tertutup), true),
            Err(_) => {
                tracing::warn!(
                    pool_id,
                    "kuota: keadaan sehat tak dikenal dibaca sebagai tertutup"
                );
                (KeadaanAkun::Tertutup, false)
            }
        };
        let sampai = angka_medan("s", medan(1))?
            .filter(|s| *s > 0 && dikenal)
            .and_then(DateTime::from_timestamp_micros);
        let gagal_beruntun = angka_medan("g", medan(2))?
            .map(|g| u32::try_from(g.max(0)).unwrap_or(u32::MAX))
            .unwrap_or(0);
        let alasan = match medan(3).map(alasan_sehat).transpose() {
            Ok(a) => a.filter(|_| dikenal),
            Err(_) => {
                tracing::warn!(pool_id, "kuota: alasan sehat tak dikenal diabaikan");
                None
            }
        };
        Ok(StatusSehat {
            keadaan,
            sampai,
            alasan,
            gagal_beruntun,
        })
    }

    async fn hapus_sehat(&self, pool_id: &str) -> Result<(), GalatStore> {
        periksa_id("pool_id", pool_id)?;
        let mut c = self.koneksi.clone();
        redis::cmd("DEL")
            .arg(kunci_sehat(pool_id))
            .query_async::<()>(&mut c)
            .await
            .map_err(|e| {
                metrik::redis_failclosed(self.komponen);
                GalatStore::from(e)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_after_dibulatkan_ke_atas_minimal_satu() {
        assert_eq!(detik_naik(0), 1);
        assert_eq!(detik_naik(1), 1);
        assert_eq!(detik_naik(1_000_000), 1);
        assert_eq!(detik_naik(1_000_001), 2);
        assert_eq!(detik_naik(-5), 1);
    }

    fn status(tunggu: i64) -> StatusToken {
        StatusToken {
            terpakai: 0,
            slot_aktif: 0,
            kedaluwarsa: 0,
            tunggu_mikro: tunggu,
            isi: 0,
            isi_porsi: 0,
        }
    }

    #[test]
    fn hanya_diberikan_yang_boleh_memulai_percobaan() {
        assert!(HasilToken::Diberikan(status(0)).diberikan());
        for h in [
            HasilToken::KuotaHabis(status(0)),
            HasilToken::KonkurensiPenuh(status(0)),
            HasilToken::RetryBudgetHabis(status(0)),
            HasilToken::PorsiSyncHabis(status(0)),
            HasilToken::RateLimit(status(0)),
            HasilToken::SlotGanda(status(0)),
        ] {
            assert!(!h.diberikan(), "{h:?}");
        }
    }

    #[test]
    fn akun_istirahat_tidak_boleh_memulai_percobaan() {
        assert!(!HasilToken::AkunIstirahat(status(0)).diberikan());
    }

    #[test]
    fn akun_istirahat_membawa_waktu_pulihnya_sebagai_retry_after() {
        assert_eq!(
            HasilToken::AkunIstirahat(status(30_000_000)).retry_after_detik(),
            Some(30)
        );
        assert_eq!(
            HasilToken::AkunIstirahat(status(2_500_000)).retry_after_detik(),
            Some(3)
        );
    }

    #[test]
    fn jawaban_rute_membuang_penanda_probe_sebelum_membaca_sumber_anggaran() {
        let ok = |ekor: Vec<Value>| {
            let mut j: Vec<Value> = vec![Value::SimpleString("ok".into())];
            j.extend([0, 1, 0, 0, 5, 0].map(Value::Int));
            j.extend(ekor);
            j
        };
        let biasa = hasil_token_rute(&ok(vec![]), "p1").unwrap();
        assert!(biasa.hasil.diberikan() && !biasa.probe);
        let probe = hasil_token_rute(&ok(vec![Value::Int(1)]), "p1").unwrap();
        assert!(probe.hasil.diberikan() && probe.probe);
        let istirahat = [
            Value::SimpleString("akun_istirahat".into()),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(7_000_000),
            Value::Int(0),
            Value::Int(0),
        ];
        let h = hasil_token_rute(&istirahat, "p1").unwrap();
        assert_eq!(
            h.hasil,
            HasilToken::AkunIstirahat(StatusToken {
                tunggu_mikro: 7_000_000,
                ..status(0)
            })
        );
        assert!(!h.probe);
        // a probe marker on a refusal is a script bug, not a decision
        let mut buruk = istirahat.to_vec();
        buruk.push(Value::Int(1));
        assert!(matches!(
            hasil_token_rute(&buruk, "p1"),
            Err(GalatStore::JawabanTakTerduga(_))
        ));
    }

    #[test]
    fn jawaban_intake_akun_terbuka_membawa_tunggu() {
        let j = [
            Value::SimpleString("akun_terbuka".into()),
            Value::Int(45_000_000),
        ];
        assert_eq!(
            hasil_intake(&j).unwrap(),
            HasilIntake::AkunTerbuka {
                tunggu_mikro: 45_000_000
            }
        );
    }

    #[test]
    fn retry_after_hanya_untuk_penolakan_berbentuk_rate() {
        assert_eq!(
            HasilToken::RateLimit(status(2_500_000)).retry_after_detik(),
            Some(3)
        );
        assert_eq!(
            HasilToken::PorsiSyncHabis(status(0)).retry_after_detik(),
            Some(1)
        );
        assert_eq!(HasilToken::KuotaHabis(status(9)).retry_after_detik(), None);
        assert_eq!(
            HasilPenolakan::Dibatasi {
                tunggu_mikro: 400_000
            }
            .retry_after_detik(),
            Some(1)
        );
        assert_eq!(
            HasilPenolakan::Lolos { sisa_token: 3 }.retry_after_detik(),
            None
        );
    }

    #[test]
    fn slot_kedaluwarsa_berarti_jangan_panggil_upstream() {
        assert!(!HasilTambah::SlotKedaluwarsa { attempts: 5 }.boleh_memanggil_upstream());
        assert!(
            HasilTambah::Dicatat {
                attempts: 1,
                terpakai: 1,
                kuota: 10
            }
            .boleh_memanggil_upstream()
        );
        // A recorded attempt over quota is an alarm, not a refusal: the attempt
        // already counts, so the call proceeds (the log row exists).
        assert!(
            HasilTambah::DicatatTerlampaui {
                attempts: 11,
                terpakai: 11,
                kuota: 10
            }
            .boleh_memanggil_upstream()
        );
    }

    #[test]
    fn member_dan_id_divalidasi_sebelum_ke_redis() {
        assert!(periksa_member("req-1", 1).is_ok());
        assert!(periksa_member("req:1", 1).is_err());
        assert!(periksa_member("", 1).is_err());
        assert!(periksa_member("req-1", 0).is_err());
        assert!(periksa_id("client_id", "c-1").is_ok());
        assert!(periksa_id("client_id", "c{1}").is_err());
    }
}
