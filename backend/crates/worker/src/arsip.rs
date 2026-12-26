//! The archive job of `transaction_log` (ADR-0006 section 8, BE-4).
//!
//! The controller publishes a `provider_id` to [`poolrouter_core::queue::ANTREAN_ARSIP`] when that provider has rows
//! older than the online window (`fn_arsip_batas_tanggal`). The queue carries a bare UUID, so the worker finds the
//! dates itself, oldest first, and archives one unit (provider, WIB date) at a time with the role `pr_job_arsip`.
//!
//! One unit goes through these steps, and every one of them can be repeated after a crash at any point:
//!
//! 1. write the object under a key with a fresh attempt id (the port never overwrites, so two writers that both think
//!    they own the unit write side by side and neither can replace the other's object);
//! 2. insert the manifest as `ditulis` (or move a `gagal_verifikasi` one back to `ditulis`, only if it still is);
//! 3. read the object back and compare size, SHA-256, row count and key version (DQ-15), then open one sealed cell with
//!    this process's KEK (N3): the digest proves the bytes are the ones written, the cell proves they open;
//! 4. the manifest becomes `terverifikasi` (only from `ditulis`);
//! 5. in one transaction the rows of the unit get `archived_at` and are counted; the transaction rolls back, and the
//!    unit becomes `gagal_verifikasi` (so it is written again), unless the rows of the window are exactly the manifest's
//!    `jumlah_baris` and all are marked (a row that arrived late is never marked as archived by accident);
//! 6. `fn_arsip_hapus_online` deletes them and sets `online_dihapus` in one transaction (AR-04). It re-checks that the
//!    manifest is verified, the date is past retention and the counts agree, so no row goes without a verified object
//!    even when this code is wrong. Rows that H-02 still holds stay online (and stay in the object); the second pass
//!    ([`JobArsip::lepas_ditahan_provider`]) releases them once data balikan stops holding them.
//!
//! What the job refuses to do is as important:
//!
//! - **It never writes for a unit whose manifest says `online_dihapus` or `objek_dihapus`**, and it never moves a
//!   manifest anywhere it did not just read it: every status change names the status it expects and checks that exactly
//!   one row changed. When it finds the manifest in another state it stops (`GalatJob::ManifestBerubah`) instead of
//!   carrying on with a stale picture. The database backs this up: a manifest that reached `online_dihapus` is frozen by
//!   trigger. Two workers on the same unit exclude each other with a session advisory lock, but a lock is only as good
//!   as the connection that holds it (a drop, a long pause), so none of the above relies on it.
//! - **It marks a unit failed only on a verdict about the object** (a different digest, size, count or key version, a
//!   cell that does not open, the store saying "not found"). A store that does not answer says nothing about the object:
//!   the unit stays as it is and the next cycle checks again.
//! - **It does not look at a date again once the unit is `online_dihapus` or `objek_dihapus`**, and says so once per
//!   process (a late row there is not archived by this job; [`JobArsip::unit_macet`] is the health query).
//!
//! The sealed `payload` cell of each archive row holds the whole `transaction_log` row as JSON (minus `nik`, which has
//! its own sealed cell), so the restore worker can rebuild the row without knowing the column list.
//!
//! Memory: one unit is read into memory, sorted, sealed and written as one object. A provider-day is about 3 GB with
//! full payloads (ADR-0001 section 1), and the rows as read plus the sealed object are both alive at once, so plan for
//! a small multiple of the largest provider-day (an estimate, not a measurement). The ceiling is **one unit per worker
//! process**: the archive queue is consumed with prefetch [`PREFETCH_ARSIP`] = 1, so one message (one provider) is in
//! flight, and its units run one after another. The restore loop runs next to it and holds at most one object's rows.
//! // ponytail: one object in memory, upgrade path: multipart upload from a row stream.

use std::collections::HashSet;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, NaiveDate, Utc};
use poolrouter_core::admin::{Nik, NilaiAman};
use poolrouter_core::arsip::metrik::{HasilJob, arsip_job_dicatat};
use poolrouter_core::arsip::{
    BacaArsip, BarisArsip, GalatArsip, GalatVerifikasi, KunciObjek, ParameterTulis, PembacaArsip,
    PembungkusDek, PenyimpanArsip, RentangKodeTransaksi, RingkasanObjek, TulisArsip, Verifikasi,
    VersiKunciHmac,
};
use poolrouter_core::nik_hmac::{GalatNikHmac, KunciNikHmac, nik_hmac, nik_hmac_tanpa_nik};
use sqlx::{PgPool, Row};
use uuid::Uuid;

/// `arsip_manifest.format` of the objects this job writes.
pub const FORMAT_OBJEK: &str = "parquet-zstd-1";
/// `arsip_manifest.versi_contract`: the data contract the row layout follows.
pub const VERSI_CONTRACT: &str = "0.9.5";
/// Prefetch of the archive queue consumer: one message in flight, so one unit in memory (see the module documentation).
pub const PREFETCH_ARSIP: u16 = 1;
/// How many units one queue message may process. Bounded so one message cannot hold the consumer for days; the
/// controller republishes while units remain.
pub const UNIT_PER_PESAN: i64 = 14;

/// The steps of a unit, for tests that stop the job after one of them (a simulated crash). Production code never
/// sets a stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Langkah {
    /// The rows of the unit are in memory, nothing is written yet.
    BarisDibaca,
    ObjekDitulis,
    ManifestDitulis,
    ObjekDiperiksa,
    ManifestTerverifikasi,
    BarisDitandai,
}

/// A test seam: called at every [`Langkah`] and awaited, so a test can do something to the world while the job stands
/// still at that step (another worker finishing the unit, a lock lost). Production code never sets one.
pub type Sela = Arc<dyn Fn(Langkah) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// What happened to one unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HasilUnit {
    /// The object is verified and the online rows are gone (except the ones data balikan still holds).
    Selesai { baris: i64, dihapus: i64 },
    /// Nothing to do now.
    Dilewati(AlasanLewat),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlasanLewat {
    /// Another worker holds the unit.
    SedangDikerjakan,
    /// The date is inside the online window.
    DalamJendela,
    /// No completed rows for the date.
    Kosong,
    /// The manifest says `online_dihapus` and no unarchived row remains.
    SudahSelesai,
}

/// Why a unit failed. No variant carries a NIK, a payload or a key.
#[derive(Debug)]
pub enum GalatJob {
    Basis(sqlx::Error),
    Arsip(GalatArsip),
    Verifikasi(GalatVerifikasi),
    Nik(GalatNikHmac),
    /// The data disagrees with what the job may assume; nothing was changed.
    Tidak(String),
    /// The manifest is not in the state this run read it in (another writer moved it). The job stops; it does not write.
    /// Carries the status found now.
    ManifestBerubah(String),
    /// A test stopped the job after this step.
    Dihentikan(Langkah),
}

impl fmt::Display for GalatJob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Basis(e) => write!(f, "database: {e}"),
            Self::Arsip(e) => write!(f, "arsip: {e}"),
            Self::Verifikasi(e) => write!(f, "verifikasi: {e}"),
            Self::Nik(e) => write!(f, "hmac nik: {e}"),
            Self::Tidak(s) => f.write_str(s),
            Self::ManifestBerubah(s) => write!(
                f,
                "manifest berubah di bawah kaki (sekarang {s}); berhenti tanpa menulis"
            ),
            Self::Dihentikan(l) => write!(f, "dihentikan setelah {l:?}"),
        }
    }
}

impl std::error::Error for GalatJob {}

impl GalatJob {
    /// Is this a verdict about the object (so the unit is marked `gagal_verifikasi` and written again), as opposed to a
    /// store or database that did not answer (so the unit stays as it is and the check is repeated)? A cell that does
    /// not open, a different digest, size, count or key version, and a missing object are verdicts. `Arsip(Penyimpanan)`
    /// and `Arsip(Parquet)` come from the reads of the object after its digest already matched, so they are the store.
    fn objek_rusak(&self) -> bool {
        match self {
            Self::Verifikasi(v) => !v.sementara(),
            Self::Arsip(GalatArsip::Penyimpanan(_) | GalatArsip::Parquet(_)) => false,
            Self::Arsip(_) | Self::Tidak(_) => true,
            Self::Basis(_) | Self::Nik(_) | Self::ManifestBerubah(_) | Self::Dihentikan(_) => false,
        }
    }
}

impl From<sqlx::Error> for GalatJob {
    fn from(e: sqlx::Error) -> Self {
        Self::Basis(e)
    }
}
impl From<GalatArsip> for GalatJob {
    fn from(e: GalatArsip) -> Self {
        Self::Arsip(e)
    }
}
impl From<GalatVerifikasi> for GalatJob {
    fn from(e: GalatVerifikasi) -> Self {
        Self::Verifikasi(e)
    }
}
impl From<GalatNikHmac> for GalatJob {
    fn from(e: GalatNikHmac) -> Self {
        Self::Nik(e)
    }
}

/// The manifest row of a unit, as far as the job reads it.
struct Manifest {
    manifest_id: Uuid,
    status: String,
    objek_kunci: String,
    sha256: String,
    ukuran_byte: i64,
    jumlah_baris: i64,
    kunci_hmac_versi: Option<i32>,
}

/// The window of a unit in absolute time.
struct Jendela {
    awal: DateTime<Utc>,
    akhir: DateTime<Utc>,
}

pub struct JobArsip {
    pool: PgPool,
    penyimpan: Arc<dyn PenyimpanArsip>,
    pembungkus: Arc<dyn PembungkusDek>,
    kunci_nik: Arc<KunciNikHmac>,
    /// Tests only: fail right after this step, the way a crash would.
    pub henti_setelah: Option<Langkah>,
    /// Tests only: awaited at every step, before `henti_setelah` is looked at.
    pub sela: Option<Sela>,
    /// Stuck units already reported by this process: the report is made once, not every cycle.
    macet_dilaporkan: Mutex<HashSet<(Uuid, NaiveDate)>>,
}

impl JobArsip {
    /// `pool` must be the `pr_job_arsip` pool: the grants are part of what the tests check.
    pub fn baru(
        pool: PgPool,
        penyimpan: Arc<dyn PenyimpanArsip>,
        pembungkus: Arc<dyn PembungkusDek>,
        kunci_nik: Arc<KunciNikHmac>,
    ) -> Self {
        Self {
            pool,
            penyimpan,
            pembungkus,
            kunci_nik,
            henti_setelah: None,
            sela: None,
            macet_dilaporkan: Mutex::new(HashSet::new()),
        }
    }

    async fn titik(&self, langkah: Langkah) -> Result<(), GalatJob> {
        if let Some(sela) = &self.sela {
            sela(langkah).await;
        }
        if self.henti_setelah == Some(langkah) {
            return Err(GalatJob::Dihentikan(langkah));
        }
        Ok(())
    }

    /// Archive every due unit of `provider_id`, oldest first, at most [`UNIT_PER_PESAN`]. A unit that fails does not
    /// stop the ones after it; the failures are returned with their dates.
    pub async fn jalankan_provider(
        &self,
        provider_id: Uuid,
    ) -> Result<Vec<(NaiveDate, Result<HasilUnit, GalatJob>)>, GalatJob> {
        let batas: NaiveDate = sqlx::query_scalar("SELECT fn_arsip_batas_tanggal()")
            .fetch_one(&self.pool)
            .await?;
        // Dates with completed rows that were never marked archived, plus units a crash left half way (a manifest
        // that is not finished): their rows may already carry archived_at, so the first query would not see them.
        // A date whose manifest is already `online_dihapus` or `objek_dihapus` is not a candidate: the job does not write
        // for it (a late row there would only make it fail every cycle), and [`Self::unit_macet`] reports it.
        let tanggal: Vec<NaiveDate> = sqlx::query_scalar(
            "SELECT x.d FROM (
                SELECT DISTINCT (requested_at AT TIME ZONE 'Asia/Jakarta')::date AS d
                  FROM transaction_log
                 WHERE provider_id = $1 AND status_akses IS NOT NULL AND archived_at IS NULL
                   AND requested_at < ($2::date::timestamp AT TIME ZONE 'Asia/Jakarta')
                UNION
                SELECT tanggal_wib FROM arsip_manifest
                 WHERE tabel_sumber = 'transaction_log' AND provider_id = $1 AND tanggal_wib < $2
                   AND status IN ('ditulis', 'terverifikasi', 'gagal_verifikasi')
              ) x
             WHERE NOT EXISTS (
                SELECT 1 FROM arsip_manifest m
                 WHERE m.tabel_sumber = 'transaction_log' AND m.provider_id = $1 AND m.tanggal_wib = x.d
                   AND m.status IN ('online_dihapus', 'objek_dihapus'))
             ORDER BY x.d LIMIT $3",
        )
        .bind(provider_id)
        .bind(batas)
        .bind(UNIT_PER_PESAN)
        .fetch_all(&self.pool)
        .await?;
        self.laporkan_unit_macet(provider_id).await;
        let mut hasil = Vec::with_capacity(tanggal.len());
        for t in tanggal {
            hasil.push((t, self.jalankan_unit(provider_id, t).await));
        }
        Ok(hasil)
    }

    /// Dates of `provider_id` that still have completed rows without `archived_at` although their unit is already
    /// `online_dihapus` or `objek_dihapus`, with that status. Rows a late attempt wrote after the unit was finished: this job
    /// does not archive them (the object is the only copy of the rest and is never rewritten), so someone has to decide.
    /// This is the health query of the runbook.
    pub async fn unit_macet(
        &self,
        provider_id: Uuid,
    ) -> Result<Vec<(NaiveDate, String)>, sqlx::Error> {
        sqlx::query_as(
            "SELECT DISTINCT m.tanggal_wib, m.status
               FROM transaction_log l
               JOIN arsip_manifest m ON m.tabel_sumber = 'transaction_log' AND m.provider_id = l.provider_id
                                    AND m.tanggal_wib = (l.requested_at AT TIME ZONE 'Asia/Jakarta')::date
                                    AND m.status IN ('online_dihapus', 'objek_dihapus')
              WHERE l.provider_id = $1 AND l.status_akses IS NOT NULL AND l.archived_at IS NULL
              ORDER BY m.tanggal_wib",
        )
        .bind(provider_id)
        .fetch_all(&self.pool)
        .await
    }

    /// Log each stuck unit once per process. A failed health query is logged at debug level: it is not worth a page.
    async fn laporkan_unit_macet(&self, provider_id: Uuid) {
        match self.unit_macet(provider_id).await {
            Ok(macet) => {
                for (tanggal, status) in macet {
                    let baru = self
                        .macet_dilaporkan
                        .lock()
                        .is_ok_and(|mut d| d.insert((provider_id, tanggal)));
                    if baru {
                        tracing::error!(provider_id = %provider_id, tanggal = %tanggal, status = %status,
                            "arsip: unit macet: ada baris sesudah unit selesai; tidak diarsipkan ulang (lihat runbook arsip-log)");
                    }
                }
            }
            Err(e) => tracing::debug!(error = %e, "arsip: pemeriksaan unit macet gagal"),
        }
    }

    /// One unit. Safe to call again after any failure, and safe to call from two workers at once. Counts the outcome in
    /// `poolrouter_arsip_job_total{hasil}`.
    pub async fn jalankan_unit(
        &self,
        provider_id: Uuid,
        tanggal: NaiveDate,
    ) -> Result<HasilUnit, GalatJob> {
        let hasil = self.unit_dengan_kunci(provider_id, tanggal).await;
        arsip_job_dicatat(match &hasil {
            Ok(HasilUnit::Selesai { .. }) => HasilJob::Selesai,
            Ok(HasilUnit::Dilewati(_)) => HasilJob::Dilewati,
            Err(_) => HasilJob::Gagal,
        });
        hasil
    }

    async fn unit_dengan_kunci(
        &self,
        provider_id: Uuid,
        tanggal: NaiveDate,
    ) -> Result<HasilUnit, GalatJob> {
        let nama_kunci = format!("arsip:{provider_id}:{tanggal}");
        let mut penahan = self.pool.acquire().await?;
        let dapat: bool =
            sqlx::query_scalar("SELECT pg_try_advisory_lock(hashtextextended($1, 0))")
                .bind(&nama_kunci)
                .fetch_one(&mut *penahan)
                .await?;
        if !dapat {
            return Ok(HasilUnit::Dilewati(AlasanLewat::SedangDikerjakan));
        }
        let hasil = self.unit_terkunci(provider_id, tanggal).await;
        let lepas = sqlx::query("SELECT pg_advisory_unlock(hashtextextended($1, 0))")
            .bind(&nama_kunci)
            .execute(&mut *penahan)
            .await;
        if lepas.is_err() {
            // A connection that may still hold the lock must not go back to the pool.
            drop(penahan.detach());
        }
        hasil
    }

    async fn unit_terkunci(
        &self,
        provider_id: Uuid,
        tanggal: NaiveDate,
    ) -> Result<HasilUnit, GalatJob> {
        let batas: NaiveDate = sqlx::query_scalar("SELECT fn_arsip_batas_tanggal()")
            .fetch_one(&self.pool)
            .await?;
        if tanggal >= batas {
            return Ok(HasilUnit::Dilewati(AlasanLewat::DalamJendela));
        }
        let jendela = self.jendela(tanggal).await?;
        let mut manifest = self.baca_manifest(provider_id, tanggal).await?;

        let status = manifest.as_ref().map(|m| m.status.clone());
        match status.as_deref() {
            Some("online_dihapus") => {
                let sisa = self.hitung_belum_diarsip(provider_id, &jendela).await?;
                if sisa > 0 {
                    return Err(GalatJob::Tidak(format!(
                        "unit {provider_id} {tanggal}: {sisa} baris baru sesudah online_dihapus; objek tidak ditimpa"
                    )));
                }
                return Ok(HasilUnit::Dilewati(AlasanLewat::SudahSelesai));
            }
            Some("objek_dihapus") => {
                return Err(GalatJob::Tidak(format!(
                    "unit {provider_id} {tanggal}: objek sudah dihapus oleh lifecycle; tidak ditulis ulang"
                )));
            }
            // The object was written before a crash: check it instead of writing a second one.
            Some("ditulis") => {
                if let Some(m) = manifest.as_mut() {
                    match self.periksa_dari_manifest(provider_id, tanggal, m).await {
                        Ok(()) => {
                            self.titik(Langkah::ObjekDiperiksa).await?;
                            self.tandai_terverifikasi(m.manifest_id, &m.objek_kunci, &m.sha256)
                                .await?;
                            m.status = "terverifikasi".to_owned();
                        }
                        Err(e) if e.objek_rusak() => {
                            tracing::warn!(provider_id = %provider_id, tanggal = %tanggal, error = %e,
                                "arsip: objek yang tertulis gagal diperiksa, ditulis ulang");
                            self.tandai_gagal(m.manifest_id, "ditulis", &m.objek_kunci, &m.sha256)
                                .await?;
                            m.status = "gagal_verifikasi".to_owned();
                        }
                        // The store did not answer: nothing is known about the object, so nothing is changed.
                        Err(e) => return Err(e),
                    }
                }
            }
            _ => {}
        }

        let perlu_tulis = manifest
            .as_ref()
            .is_none_or(|m| m.status == "gagal_verifikasi");
        let manifest = if perlu_tulis {
            let Some(baru) = self
                .tulis_dan_periksa(provider_id, tanggal, &jendela, manifest.as_ref())
                .await?
            else {
                return Ok(HasilUnit::Dilewati(AlasanLewat::Kosong));
            };
            baru
        } else if let Some(m) = manifest {
            m
        } else {
            return Err(GalatJob::Tidak("manifest hilang".to_owned()));
        };
        self.titik(Langkah::ManifestTerverifikasi).await?;

        // The object is verified. Mark the rows (and count them, in the same transaction), then let the database delete them.
        self.tandai_baris(provider_id, tanggal, &jendela, &manifest)
            .await?;
        self.titik(Langkah::BarisDitandai).await?;
        let dihapus: i64 = sqlx::query_scalar("SELECT fn_arsip_hapus_online($1)")
            .bind(manifest.manifest_id)
            .fetch_one(&self.pool)
            .await?;
        Ok(HasilUnit::Selesai {
            baris: manifest.jumlah_baris,
            dihapus,
        })
    }

    /// The second pass of the delete: release the rows that data balikan held at the first pass (H-02: a done request of a
    /// provider with data balikan whose batch was not `diterima`, or a row an item in a batch that can still be sent points
    /// to) and that it does not hold any more. Only units that are `online_dihapus` are visited (the first pass is done and
    /// the object was verified then); the database decides which rows go (`fn_arsip_lepas_ditahan`: archived, inside the
    /// manifest range, not held, P-03 done, never more than the first pass left behind) and writes how many into
    /// `arsip_lepas_catatan`. At most [`UNIT_PER_PESAN`] units per call; the controller publishes the provider again while a
    /// unit with something to release remains.
    ///
    /// Before it asks the database, this checks that the object the manifest names is still in the bucket with the size the
    /// manifest recorded (a HEAD, not a read): the rows it deletes are then the last online copy of what the object holds.
    /// A bucket that does not answer, an object that is gone or another size means nothing is released for that unit.
    pub async fn lepas_ditahan_provider(
        &self,
        provider_id: Uuid,
    ) -> Result<Vec<(NaiveDate, Result<i64, GalatJob>)>, GalatJob> {
        let unit: Vec<(Uuid, NaiveDate)> = sqlx::query_as(
            "SELECT k.manifest_id, m.tanggal_wib
               FROM fn_arsip_lepas_kandidat($1) k
               JOIN arsip_manifest m ON m.manifest_id = k.manifest_id
              ORDER BY m.tanggal_wib, k.manifest_id LIMIT $2",
        )
        .bind(provider_id)
        .bind(UNIT_PER_PESAN)
        .fetch_all(&self.pool)
        .await?;
        let mut hasil = Vec::with_capacity(unit.len());
        for (manifest_id, tanggal) in unit {
            hasil.push((
                tanggal,
                self.lepas_unit(provider_id, tanggal, manifest_id).await,
            ));
        }
        Ok(hasil)
    }

    async fn lepas_unit(
        &self,
        provider_id: Uuid,
        tanggal: NaiveDate,
        manifest_id: Uuid,
    ) -> Result<i64, GalatJob> {
        let m = self
            .baca_manifest(provider_id, tanggal)
            .await?
            .ok_or_else(|| GalatJob::ManifestBerubah("tidak ada".to_owned()))?;
        if m.manifest_id != manifest_id || m.status != "online_dihapus" {
            return Err(GalatJob::ManifestBerubah(m.status));
        }
        let kunci = KunciObjek::dari_manifest(
            &provider_id.to_string(),
            &tanggal.to_string(),
            &m.objek_kunci,
        )
        .map_err(|_| GalatJob::Tidak("kunci objek di manifest bukan kunci unit ini".to_owned()))?;
        match self.penyimpan.head(&kunci).await? {
            Some(ukuran) if i64::try_from(ukuran) == Ok(m.ukuran_byte) => {}
            Some(ukuran) => {
                return Err(GalatJob::Tidak(format!(
                    "unit {provider_id} {tanggal}: objek berukuran {ukuran} byte, manifest mencatat {}; tidak ada baris yang dilepas",
                    m.ukuran_byte
                )));
            }
            None => {
                return Err(GalatJob::Tidak(format!(
                    "unit {provider_id} {tanggal}: objek tidak ada di penyimpan; tidak ada baris yang dilepas"
                )));
            }
        }
        let dilepas: i64 = sqlx::query_scalar("SELECT fn_arsip_lepas_ditahan($1)")
            .bind(manifest_id)
            .fetch_one(&self.pool)
            .await?;
        Ok(dilepas)
    }

    /// Mark the rows of the unit (`archived_at`) and count them in the same transaction. The transaction commits only when
    /// the completed rows of the window are exactly the manifest's `jumlah_baris` and every one of them is marked. Counting
    /// the rows left after the UPDATE, not the rows the UPDATE touched, is what keeps a rerun after a crash at
    /// [`Langkah::BarisDitandai`] working: its rows already carry the mark, so the UPDATE touches none. Otherwise the mark is
    /// rolled back and the unit becomes `gagal_verifikasi`, so the next cycle writes the object again with the rows as they
    /// are now (a row that arrived late, or one the object never held).
    async fn tandai_baris(
        &self,
        provider_id: Uuid,
        tanggal: NaiveDate,
        j: &Jendela,
        m: &Manifest,
    ) -> Result<(), GalatJob> {
        let mut tx = self.pool.begin().await?;
        // The manifest is read under a row lock in this transaction: a worker that marks the object bad (or a writer that
        // replaces it) waits for the commit, and one that got there first is seen here. Stamping rows against a status read
        // earlier, outside the transaction, is the window this closes.
        let status: Option<String> = sqlx::query_scalar(
            "SELECT status FROM arsip_manifest WHERE manifest_id = $1 AND objek_kunci = $2 AND sha256 = $3 FOR UPDATE",
        )
        .bind(m.manifest_id)
        .bind(&m.objek_kunci)
        .bind(&m.sha256)
        .fetch_optional(&mut *tx)
        .await?;
        if status.as_deref() != Some("terverifikasi") {
            tx.rollback().await?;
            return Err(self.manifest_berubah_id(m.manifest_id).await);
        }
        sqlx::query(
            "UPDATE transaction_log SET archived_at = now()
              WHERE provider_id = $1 AND requested_at >= $2 AND requested_at < $3
                AND status_akses IS NOT NULL AND archived_at IS NULL",
        )
        .bind(provider_id)
        .bind(j.awal)
        .bind(j.akhir)
        .execute(&mut *tx)
        .await?;
        let (ada, bertanda): (i64, i64) = sqlx::query_as(
            "SELECT count(*), count(*) FILTER (WHERE archived_at IS NOT NULL) FROM transaction_log
              WHERE provider_id = $1 AND requested_at >= $2 AND requested_at < $3 AND status_akses IS NOT NULL",
        )
        .bind(provider_id)
        .bind(j.awal)
        .bind(j.akhir)
        .fetch_one(&mut *tx)
        .await?;
        if ada != m.jumlah_baris || bertanda != m.jumlah_baris {
            tx.rollback().await?;
            self.tandai_gagal(m.manifest_id, "terverifikasi", &m.objek_kunci, &m.sha256)
                .await?;
            return Err(GalatJob::Tidak(format!(
                "unit {provider_id} {tanggal}: {ada} baris online ({bertanda} bertanda), manifest mencatat {}; tanda dibatalkan, objek ditulis ulang",
                m.jumlah_baris
            )));
        }
        tx.commit().await?;
        Ok(())
    }

    /// Read the rows, seal and write the object, record the manifest as `ditulis`, check the object, mark the
    /// manifest `terverifikasi`. `None` when the unit has no completed rows. `lama` is the manifest this run read (a
    /// `gagal_verifikasi` one) or `None`; the run writes only while the database still shows exactly that.
    async fn tulis_dan_periksa(
        &self,
        provider_id: Uuid,
        tanggal: NaiveDate,
        jendela: &Jendela,
        lama: Option<&Manifest>,
    ) -> Result<Option<Manifest>, GalatJob> {
        let baris = self.baca_baris(provider_id, jendela).await?;
        if baris.is_empty() {
            return Ok(None);
        }
        self.titik(Langkah::BarisDibaca).await?;
        // Reading the rows took a while. Before the first write, the manifest must still be what this run started from;
        // another writer may have finished the unit in the meantime (and deleted its rows).
        self.pastikan_manifest_sama(provider_id, tanggal, lama)
            .await?;
        let (isi, mut ringkasan) =
            TulisArsip::tulis(baris, &ParameterTulis::transaction_log(), &*self.pembungkus).await?;
        let dek = BacaArsip::dek_terbungkus_dari_bytes(&isi)?;
        let kunci = KunciObjek::unit_transaction_log(
            &provider_id.to_string(),
            &tanggal.to_string(),
            &Uuid::now_v7().simple().to_string(),
        )?;
        self.penyimpan.put(&kunci, isi).await?;
        ringkasan.kunci = kunci.clone();
        self.titik(Langkah::ObjekDitulis).await?;

        let manifest_id = self
            .simpan_manifest(provider_id, tanggal, &ringkasan, dek.as_bytes(), lama)
            .await?;
        self.titik(Langkah::ManifestDitulis).await?;

        if let Err(e) = self.periksa_objek(&ringkasan).await {
            if e.objek_rusak() {
                self.tandai_gagal(
                    manifest_id,
                    "ditulis",
                    ringkasan.kunci.as_str(),
                    &ringkasan.sha256,
                )
                .await?;
            }
            return Err(e);
        }
        self.titik(Langkah::ObjekDiperiksa).await?;
        self.tandai_terverifikasi(manifest_id, ringkasan.kunci.as_str(), &ringkasan.sha256)
            .await?;
        Ok(Some(Manifest {
            manifest_id,
            status: "terverifikasi".to_owned(),
            objek_kunci: kunci.to_string(),
            sha256: ringkasan.sha256,
            ukuran_byte: ringkasan.ukuran as i64,
            jumlah_baris: ringkasan.jumlah_baris,
            kunci_hmac_versi: Some(ringkasan.kunci_hmac_versi.nilai()),
        }))
    }

    /// The whole check of a written object: the summary against the bytes ([`Verifikasi`]), then one sealed cell opened with
    /// this process's KEK ([`BacaArsip::periksa_dekripsi`]).
    async fn periksa_objek(&self, ringkasan: &RingkasanObjek) -> Result<(), GalatJob> {
        Verifikasi::verifikasi(&*self.penyimpan, ringkasan).await?;
        // upcast: the check only reads
        let pembaca: Arc<dyn PembacaArsip> = self.penyimpan.clone();
        BacaArsip::periksa_dekripsi(
            pembaca,
            Arc::new(ringkasan.kunci.clone()),
            &*self.pembungkus,
        )
        .await?;
        Ok(())
    }

    /// The database still shows the manifest this run started from: none when `lama` is `None`, the same row in the same
    /// status otherwise. Anything else means another writer got there first.
    async fn pastikan_manifest_sama(
        &self,
        provider_id: Uuid,
        tanggal: NaiveDate,
        lama: Option<&Manifest>,
    ) -> Result<(), GalatJob> {
        let sekarang = self.baca_manifest(provider_id, tanggal).await?;
        match (lama, sekarang) {
            (None, None) => Ok(()),
            (Some(l), Some(n)) if l.manifest_id == n.manifest_id && l.status == n.status => Ok(()),
            (_, Some(n)) => Err(GalatJob::ManifestBerubah(n.status)),
            (_, None) => Err(GalatJob::ManifestBerubah("tidak ada".to_owned())),
        }
    }

    /// The rows of the unit as archive rows. `nik` is hashed with the keyed HMAC of the active version; a row
    /// without a NIK gets a pseudonym of its own so `nik_hmac` is never empty. The payload is the whole row as JSON
    /// minus `nik`.
    async fn baca_baris(
        &self,
        provider_id: Uuid,
        jendela: &Jendela,
    ) -> Result<Vec<BarisArsip>, GalatJob> {
        let versi = self.kunci_nik.versi_aktif();
        let rows = sqlx::query(
            "SELECT kode_transaksi, nik::text AS nik, requested_at, (to_jsonb(l) - 'nik')::text AS payload
               FROM transaction_log l
              WHERE provider_id = $1 AND requested_at >= $2 AND requested_at < $3 AND status_akses IS NOT NULL
              ORDER BY kode_transaksi",
        )
        .bind(provider_id)
        .bind(jendela.awal)
        .bind(jendela.akhir)
        .fetch_all(&self.pool)
        .await?;
        let mut baris = Vec::with_capacity(rows.len());
        for r in rows {
            let kode: Uuid = r.try_get("kode_transaksi")?;
            let nik: Option<String> = r.try_get("nik")?;
            let waktu: DateTime<Utc> = r.try_get("requested_at")?;
            let payload: String = r.try_get("payload")?;
            let kode_teks = kode.to_string();
            let (hmac, nik) = match nik {
                Some(teks) => {
                    let nik = Nik::parse(teks.trim())
                        .map_err(|_| GalatJob::Tidak("baris dengan NIK tidak valid".to_owned()))?;
                    (nik_hmac(&self.kunci_nik, versi, &nik)?, Some(nik))
                }
                None => (
                    nik_hmac_tanpa_nik(&self.kunci_nik, versi, &kode_teks)?,
                    None,
                ),
            };
            baris.push(BarisArsip {
                kode_transaksi: kode_teks,
                nik_hmac: hmac,
                kunci_hmac_versi: versi,
                nik: nik.map(NilaiAman::baru),
                payload: Some(NilaiAman::baru(payload)),
                terjadi_at: waktu,
            });
        }
        Ok(baris)
    }

    async fn jendela(&self, tanggal: NaiveDate) -> Result<Jendela, GalatJob> {
        let r = sqlx::query(
            "SELECT ($1::date)::timestamp AT TIME ZONE 'Asia/Jakarta' AS awal,
                    (($1::date) + 1)::timestamp AT TIME ZONE 'Asia/Jakarta' AS akhir",
        )
        .bind(tanggal)
        .fetch_one(&self.pool)
        .await?;
        Ok(Jendela {
            awal: r.try_get("awal")?,
            akhir: r.try_get("akhir")?,
        })
    }

    async fn baca_manifest(
        &self,
        provider_id: Uuid,
        tanggal: NaiveDate,
    ) -> Result<Option<Manifest>, GalatJob> {
        let r = sqlx::query(
            "SELECT manifest_id, status, objek_kunci, sha256::text AS sha256, ukuran_byte, jumlah_baris, kunci_hmac_versi
               FROM arsip_manifest
              WHERE tabel_sumber = 'transaction_log' AND provider_id = $1 AND tanggal_wib = $2",
        )
        .bind(provider_id)
        .bind(tanggal)
        .fetch_optional(&self.pool)
        .await?;
        r.map(|r| {
            Ok(Manifest {
                manifest_id: r.try_get("manifest_id")?,
                status: r.try_get("status")?,
                objek_kunci: r.try_get("objek_kunci")?,
                sha256: r.try_get("sha256")?,
                ukuran_byte: r.try_get("ukuran_byte")?,
                jumlah_baris: r.try_get("jumlah_baris")?,
                kunci_hmac_versi: r.try_get("kunci_hmac_versi")?,
            })
        })
        .transpose()
    }

    /// Insert the manifest of a fresh unit, or move the `gagal_verifikasi` one this run read back to `ditulis` under the new
    /// object. Both are conditional: the INSERT does nothing when a manifest for the unit (or the key) exists by now, the
    /// UPDATE does nothing unless the status is still `gagal_verifikasi` and the manifest still names the object key and digest this run read. A statement that changed no row means another
    /// writer moved the unit, and the run stops there (`ManifestBerubah`).
    async fn simpan_manifest(
        &self,
        provider_id: Uuid,
        tanggal: NaiveDate,
        r: &RingkasanObjek,
        dek_terbungkus: &[u8],
        lama: Option<&Manifest>,
    ) -> Result<Uuid, GalatJob> {
        let rentang = r
            .rentang_kode_transaksi
            .as_ref()
            .ok_or_else(|| GalatJob::Tidak("objek tanpa rentang kode_transaksi".to_owned()))?;
        let (min, maks) = parse_rentang(rentang)?;
        let manifest_id = lama.map_or_else(Uuid::now_v7, |m| m.manifest_id);
        let sql = if lama.is_some() {
            "UPDATE arsip_manifest SET objek_kunci = $4, format = $5, versi_contract = $6, jumlah_baris = $7,
                    kode_transaksi_min = $8, kode_transaksi_maks = $9, sha256 = $10, ukuran_byte = $11,
                    kunci_hmac_versi = $12, nik_mode = 'enkripsi_aplikasi', payload_mode = 'enkripsi_aplikasi',
                    nik_kek_id = $13, enkripsi_format_versi = 1, dek_terbungkus = $14,
                    status = 'ditulis', ditulis_at = now(), diverifikasi_at = NULL
              WHERE manifest_id = $1 AND tabel_sumber = $2 AND provider_id = $3 AND tanggal_wib = $15
                AND status = 'gagal_verifikasi' AND objek_kunci = $16 AND sha256 = $17"
        } else {
            "INSERT INTO arsip_manifest (manifest_id, tabel_sumber, provider_id, tanggal_wib, objek_kunci, format,
                    versi_contract, jumlah_baris, kode_transaksi_min, kode_transaksi_maks, sha256, ukuran_byte,
                    kunci_hmac_versi, nik_mode, payload_mode, nik_kek_id, enkripsi_format_versi, dek_terbungkus,
                    status, ditulis_at)
             SELECT $1, $2, $3, $15, $4, $5, $6, $7, $8, $9, $10, $11, $12, 'enkripsi_aplikasi', 'enkripsi_aplikasi',
                    $13, 1, $14, 'ditulis', now()
             ON CONFLICT DO NOTHING"
        };
        let mut q = sqlx::query(sql)
            .bind(manifest_id)
            .bind("transaction_log")
            .bind(provider_id)
            .bind(r.kunci.as_str())
            .bind(FORMAT_OBJEK)
            .bind(VERSI_CONTRACT)
            .bind(r.jumlah_baris)
            .bind(min)
            .bind(maks)
            .bind(&r.sha256)
            .bind(r.ukuran as i64)
            .bind(r.kunci_hmac_versi.nilai())
            .bind(self.pembungkus.kek_id())
            .bind(dek_terbungkus)
            .bind(tanggal);
        // The replaced manifest is the one this run read: its object key and digest, not only its status.
        if let Some(l) = lama {
            q = q.bind(&l.objek_kunci).bind(&l.sha256);
        }
        let ubah = q.execute(&self.pool).await?;
        if ubah.rows_affected() != 1 {
            return Err(self.manifest_berubah(provider_id, tanggal).await);
        }
        Ok(manifest_id)
    }

    /// Check the object a manifest describes, from the manifest alone (the bytes are not in memory after a crash). The
    /// key is the one the manifest stores, after checking it belongs to this unit.
    async fn periksa_dari_manifest(
        &self,
        provider_id: Uuid,
        tanggal: NaiveDate,
        m: &Manifest,
    ) -> Result<(), GalatJob> {
        let kunci = KunciObjek::dari_manifest(
            &provider_id.to_string(),
            &tanggal.to_string(),
            &m.objek_kunci,
        )
        .map_err(|_| GalatJob::Tidak("kunci objek di manifest bukan kunci unit ini".to_owned()))?;
        let versi = m
            .kunci_hmac_versi
            .ok_or_else(|| GalatJob::Tidak("manifest tanpa kunci_hmac_versi".to_owned()))
            .and_then(|v| {
                VersiKunciHmac::baru(v)
                    .map_err(|_| GalatJob::Tidak("versi kunci tidak valid".to_owned()))
            })?;
        let ringkasan = RingkasanObjek {
            kunci,
            sha256: m.sha256.clone(),
            jumlah_baris: m.jumlah_baris,
            ukuran: u64::try_from(m.ukuran_byte).unwrap_or(0),
            rentang_kode_transaksi: None,
            kunci_hmac_versi: versi,
        };
        self.periksa_objek(&ringkasan).await
    }

    /// `ditulis` -> `terverifikasi`, and only that, and only for the object this worker wrote or checked (`objek_kunci` and
    /// `sha256`): the status alone cannot tell it from an object another run put in the manifest meanwhile. No row changed
    /// means the manifest is not that `ditulis` object any more.
    async fn tandai_terverifikasi(
        &self,
        manifest_id: Uuid,
        objek_kunci: &str,
        sha256: &str,
    ) -> Result<(), GalatJob> {
        let ubah = sqlx::query(
            "UPDATE arsip_manifest SET status = 'terverifikasi', diverifikasi_at = now()
              WHERE manifest_id = $1 AND status = 'ditulis' AND objek_kunci = $2 AND sha256 = $3",
        )
        .bind(manifest_id)
        .bind(objek_kunci)
        .bind(sha256)
        .execute(&self.pool)
        .await?;
        if ubah.rows_affected() != 1 {
            return Err(self.manifest_berubah_id(manifest_id).await);
        }
        Ok(())
    }

    /// `dari` (`ditulis` or `terverifikasi`) -> `gagal_verifikasi`, for the object this worker checked (`objek_kunci` and
    /// `sha256`). No row changed means the manifest is not that `dari` object any more.
    async fn tandai_gagal(
        &self,
        manifest_id: Uuid,
        dari: &str,
        objek_kunci: &str,
        sha256: &str,
    ) -> Result<(), GalatJob> {
        let ubah = sqlx::query(
            "UPDATE arsip_manifest SET status = 'gagal_verifikasi'
              WHERE manifest_id = $1 AND status = $2 AND objek_kunci = $3 AND sha256 = $4",
        )
        .bind(manifest_id)
        .bind(dari)
        .bind(objek_kunci)
        .bind(sha256)
        .execute(&self.pool)
        .await?;
        if ubah.rows_affected() != 1 {
            return Err(self.manifest_berubah_id(manifest_id).await);
        }
        Ok(())
    }

    /// The error for a conditional manifest write that changed nothing: reread the manifest and report its status.
    async fn manifest_berubah_id(&self, manifest_id: Uuid) -> GalatJob {
        let status: Result<Option<String>, sqlx::Error> =
            sqlx::query_scalar("SELECT status FROM arsip_manifest WHERE manifest_id = $1")
                .bind(manifest_id)
                .fetch_optional(&self.pool)
                .await;
        match status {
            Ok(s) => GalatJob::ManifestBerubah(s.unwrap_or_else(|| "tidak ada".to_owned())),
            Err(e) => GalatJob::Basis(e),
        }
    }

    async fn manifest_berubah(&self, provider_id: Uuid, tanggal: NaiveDate) -> GalatJob {
        match self.baca_manifest(provider_id, tanggal).await {
            Ok(m) => {
                GalatJob::ManifestBerubah(m.map_or_else(|| "tidak ada".to_owned(), |m| m.status))
            }
            Err(e) => e,
        }
    }

    /// Completed rows of the unit that no object holds yet.
    async fn hitung_belum_diarsip(&self, provider_id: Uuid, j: &Jendela) -> Result<i64, GalatJob> {
        Ok(sqlx::query_scalar(
            "SELECT count(*) FROM transaction_log
              WHERE provider_id = $1 AND requested_at >= $2 AND requested_at < $3
                AND status_akses IS NOT NULL AND archived_at IS NULL",
        )
        .bind(provider_id)
        .bind(j.awal)
        .bind(j.akhir)
        .fetch_one(&self.pool)
        .await?)
    }
}

fn parse_rentang(r: &RentangKodeTransaksi) -> Result<(Uuid, Uuid), GalatJob> {
    let baca = |s: &str| {
        Uuid::parse_str(s).map_err(|_| GalatJob::Tidak("kode_transaksi bukan UUID".to_owned()))
    };
    Ok((baca(&r.dari)?, baca(&r.sampai)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// N2: the memory ceiling is one unit per worker process, which holds only while the archive consumer takes one message
    /// at a time (the upstream consumers keep the default of 4). `main` builds the archive queue with this constant.
    #[test]
    fn konsumer_arsip_memakai_prefetch_satu() {
        assert_eq!(PREFETCH_ARSIP, 1);
    }

    #[test]
    fn manifest_berubah_dan_galat_penyimpanan_bukan_putusan_objek() {
        use poolrouter_core::arsip::GalatVerifikasi;
        assert!(!GalatJob::ManifestBerubah("online_dihapus".to_owned()).objek_rusak());
        assert!(
            !GalatJob::Verifikasi(GalatVerifikasi::Penyimpanan("503".to_owned())).objek_rusak()
        );
        assert!(!GalatJob::Arsip(GalatArsip::Penyimpanan("503".to_owned())).objek_rusak());
        assert!(GalatJob::Verifikasi(GalatVerifikasi::ObjekHilang).objek_rusak());
        assert!(GalatJob::Arsip(GalatArsip::DekSalah).objek_rusak());
        assert!(
            GalatJob::Arsip(GalatArsip::Pembungkus("x".to_owned())).objek_rusak(),
            "KEK yang tidak membuka objek adalah putusan tentang objek ini"
        );
    }

    #[test]
    fn galat_tidak_memuat_nilai_sensitif() {
        let teks = GalatJob::Tidak("unit x: 3 baris".to_owned()).to_string();
        assert!(!teks.contains("0000000000000"));
        assert_eq!(
            GalatJob::Dihentikan(Langkah::ObjekDitulis).to_string(),
            "dihentikan setelah ObjekDitulis"
        );
    }
}
