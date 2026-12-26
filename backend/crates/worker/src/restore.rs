//! The restore worker (ADR-0006 section 8, "Pencarian arsip", option A; BE-4).
//!
//! An auditor's request is a row of `arsip_restore_permintaan` (status `antre`) written by the admin API together
//! with its `minta_restore` audit row. The worker polls that table with the role `pr_restore`, so the request never
//! goes through the broker and a NIK is never on a message: the row holds only HMACs of the NIK, one per key version
//! found in the manifests of its range, plus the last four digits.
//!
//! For each request:
//!
//! 1. claim it (`antre` or a stale `berjalan` becomes `berjalan`, `FOR UPDATE SKIP LOCKED`, so two workers never take
//!    the same one);
//! 2. for every verified manifest of the provider inside the range, read the object. The object is the one the manifest
//!    names (`objek_kunci`, checked to belong to the unit) and it must be the object the manifest describes: its size
//!    always, and its SHA-256 and row count too when the whole object is read anyway. With a NIK filter only the row
//!    groups whose bloom filter may hold one of the HMACs of that object's key version are read and only matching
//!    rows are kept (AC-17); that path checks the size, and the authentication tag of every cell it opens covers the
//!    rest. Without a filter every row is kept (the admin API caps that range at 7 days, AR-05);
//! 3. copy the rows into `arsip_pulih.transaction_log`, one small transaction per object. The insert is idempotent
//!    (`ON CONFLICT DO NOTHING`), so a stale request picked up again after a crash converges;
//! 4. in one transaction write the `restore_arsip` audit row and move the request to `siap` with an expiry
//!    (`restore_masa_berlaku_hari`, 14 days by default).
//!
//! A failure moves the request to `gagal` with a short code, never with row content. Rows of a failed or finished
//! request are removed by `fn_arsip_pulih_kedaluwarsa` when the request expires (14 days), by the same loop.
//!
//! No object is read inside a database transaction.

use std::fmt;
use std::sync::Arc;

use chrono::NaiveDate;
use poolrouter_core::arsip::metrik::{HasilRestore, restore_dicatat};
use poolrouter_core::arsip::{
    BacaArsip, BarisArsip, GalatArsip, KunciObjek, PembacaArsip, PembungkusDek, RingkasanObjek,
    SaringanNik, Verifikasi, VersiKunciHmac,
};
use poolrouter_core::audit::{AksesBaru, Aksi, Alasan, GalatAudit, Pelaku, Penulis, Peran};
use serde_json::{Map, Value};
use sqlx::{PgPool, Row};
use uuid::Uuid;

/// A request `berjalan` for longer than this is taken to be orphaned by a crash and is picked up again. The insert is
/// idempotent, so a slow worker that is still running only repeats work.
pub const BATAS_BERJALAN_MENIT: i32 = 60;
/// How many rows one INSERT carries.
const BARIS_PER_INSERT: usize = 1000;
/// A failed request keeps its rows for as long as a ready one, then expires with them.
const HARI_GAGAL_KEDALUWARSA: i32 = 14;

#[derive(Debug)]
pub enum GalatRestore {
    Basis(sqlx::Error),
    Arsip(GalatArsip),
    Audit(GalatAudit),
    /// The data disagrees with what the worker may assume.
    Tidak(&'static str),
}

impl GalatRestore {
    /// The short code stored in `error_terakhir`. A fixed vocabulary, so no row content can reach the table.
    fn kode(&self) -> &'static str {
        match self {
            Self::Basis(_) => "basis_data",
            Self::Arsip(GalatArsip::DekSalah | GalatArsip::Pembungkus(_)) => "kek_tidak_membuka",
            Self::Arsip(GalatArsip::Penyimpanan(_)) => "penyimpanan_gagal",
            Self::Arsip(_) => "objek_tidak_terbaca",
            Self::Audit(_) => "audit_gagal",
            Self::Tidak(k) => k,
        }
    }
}

impl fmt::Display for GalatRestore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Basis(e) => write!(f, "database: {e}"),
            Self::Arsip(e) => write!(f, "arsip: {e}"),
            Self::Audit(e) => write!(f, "audit: {e}"),
            Self::Tidak(k) => f.write_str(k),
        }
    }
}

impl std::error::Error for GalatRestore {}

impl From<sqlx::Error> for GalatRestore {
    fn from(e: sqlx::Error) -> Self {
        Self::Basis(e)
    }
}
impl From<GalatArsip> for GalatRestore {
    fn from(e: GalatArsip) -> Self {
        Self::Arsip(e)
    }
}
impl From<GalatAudit> for GalatRestore {
    fn from(e: GalatAudit) -> Self {
        Self::Audit(e)
    }
}

/// What one pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ringkasan {
    pub kedaluwarsa: u64,
    pub siap: Vec<Uuid>,
    pub gagal: Vec<Uuid>,
}

/// A claimed request.
struct Permintaan {
    restore_id: Uuid,
    diminta_oleh: Uuid,
    provider_id: Uuid,
    mulai: NaiveDate,
    selesai: NaiveDate,
    /// `None` restores everything in range; `Some` holds `(versi, hmac)` pairs.
    nik_hmac: Option<Vec<(i32, String)>>,
    alasan: String,
}

pub struct JobRestore {
    pool: PgPool,
    penyimpan: Arc<dyn PembacaArsip>,
    pembungkus: Arc<dyn PembungkusDek>,
}

impl JobRestore {
    /// `pool` must be the `pr_restore` pool: the grants are part of what the tests check.
    pub fn baru(
        pool: PgPool,
        penyimpan: Arc<dyn PembacaArsip>,
        pembungkus: Arc<dyn PembungkusDek>,
    ) -> Self {
        Self {
            pool,
            penyimpan,
            pembungkus,
        }
    }

    /// Expire what is due, then work through the queue until it is empty.
    pub async fn jalankan_siklus(&self) -> Result<Ringkasan, GalatRestore> {
        let mut r = Ringkasan {
            kedaluwarsa: self.kedaluwarsakan().await?,
            ..Ringkasan::default()
        };
        while let Some((id, hasil)) = self.proses_satu().await? {
            match hasil {
                Ok(()) => {
                    restore_dicatat(HasilRestore::Siap, 1);
                    r.siap.push(id);
                }
                Err(e) => {
                    tracing::warn!(restore_id = %id, kode = e.kode(), "restore gagal");
                    restore_dicatat(HasilRestore::Gagal, 1);
                    r.gagal.push(id);
                }
            }
        }
        restore_dicatat(HasilRestore::Kedaluwarsa, r.kedaluwarsa);
        Ok(r)
    }

    /// AR-07: a ready request past its expiry (and a failed one past 14 days) loses its restored rows and its
    /// pseudonyms, in one transaction per request (`fn_arsip_pulih_kedaluwarsa`).
    pub async fn kedaluwarsakan(&self) -> Result<u64, GalatRestore> {
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT restore_id FROM arsip_restore_permintaan
              WHERE (status = 'siap' AND kedaluwarsa_at <= now())
                 OR (status = 'gagal' AND diminta_at < now() - make_interval(days => $1))
              ORDER BY diminta_at",
        )
        .bind(HARI_GAGAL_KEDALUWARSA)
        .fetch_all(&self.pool)
        .await?;
        let mut n = 0;
        for id in ids {
            sqlx::query_scalar::<_, i64>("SELECT fn_arsip_pulih_kedaluwarsa($1)")
                .bind(id)
                .fetch_one(&self.pool)
                .await?;
            n += 1;
        }
        Ok(n)
    }

    /// Claim and run one request. `None` when nothing is waiting. The outer error is a failure to claim; a failure
    /// of the restore itself is recorded on the request and returned inside.
    pub async fn proses_satu(
        &self,
    ) -> Result<Option<(Uuid, Result<(), GalatRestore>)>, GalatRestore> {
        let Some(p) = self.ambil().await? else {
            return Ok(None);
        };
        let id = p.restore_id;
        let hasil = self.pulihkan(&p).await;
        if let Err(e) = &hasil {
            sqlx::query(
                "UPDATE arsip_restore_permintaan SET status = 'gagal', error_terakhir = $2
                  WHERE restore_id = $1 AND status = 'berjalan'",
            )
            .bind(id)
            .bind(e.kode())
            .execute(&self.pool)
            .await?;
        }
        Ok(Some((id, hasil)))
    }

    async fn ambil(&self) -> Result<Option<Permintaan>, GalatRestore> {
        let r = sqlx::query(
            "UPDATE arsip_restore_permintaan SET status = 'berjalan', mulai_at = now(), error_terakhir = NULL
              WHERE restore_id = (
                SELECT restore_id FROM arsip_restore_permintaan
                 WHERE status = 'antre'
                    OR (status = 'berjalan' AND mulai_at < now() - make_interval(mins => $1))
                 ORDER BY diminta_at LIMIT 1 FOR UPDATE SKIP LOCKED)
              RETURNING restore_id, diminta_oleh, provider_id, rentang_mulai, rentang_selesai,
                        nik_hmac_per_versi, alasan",
        )
        .bind(BATAS_BERJALAN_MENIT)
        .fetch_optional(&self.pool)
        .await?;
        let Some(r) = r else {
            return Ok(None);
        };
        let json: Option<Value> = r.try_get("nik_hmac_per_versi")?;
        Ok(Some(Permintaan {
            restore_id: r.try_get("restore_id")?,
            diminta_oleh: r.try_get("diminta_oleh")?,
            provider_id: r.try_get("provider_id")?,
            mulai: r.try_get("rentang_mulai")?,
            selesai: r.try_get("rentang_selesai")?,
            nik_hmac: json.map(|j| baca_hmac(&j)).transpose()?,
            alasan: r.try_get("alasan")?,
        }))
    }

    async fn pulihkan(&self, p: &Permintaan) -> Result<(), GalatRestore> {
        let manifest = sqlx::query(
            "SELECT tanggal_wib, objek_kunci, kunci_hmac_versi, sha256::text AS sha256, ukuran_byte, jumlah_baris
               FROM arsip_manifest
              WHERE tabel_sumber = 'transaction_log' AND provider_id = $1 AND tanggal_wib BETWEEN $2 AND $3
                AND status IN ('terverifikasi', 'online_dihapus')
              ORDER BY tanggal_wib",
        )
        .bind(p.provider_id)
        .bind(p.mulai)
        .bind(p.selesai)
        .fetch_all(&self.pool)
        .await?;

        let mut jumlah: i64 = 0;
        for m in manifest {
            let tanggal: NaiveDate = m.try_get("tanggal_wib")?;
            let tersimpan: String = m.try_get("objek_kunci")?;
            let versi: Option<i32> = m.try_get("kunci_hmac_versi")?;
            let sha256: String = m.try_get("sha256")?;
            let ukuran_byte: i64 = m.try_get("ukuran_byte")?;
            let jumlah_baris: i64 = m.try_get("jumlah_baris")?;
            // The key comes from the manifest (the object of the attempt that counts); it must belong to this unit.
            let kunci = KunciObjek::dari_manifest(
                &p.provider_id.to_string(),
                &tanggal.to_string(),
                &tersimpan,
            )
            .map_err(|_| GalatRestore::Tidak("kunci_objek_tidak_cocok"))?;
            let ringkasan = RingkasanObjek {
                kunci: kunci.clone(),
                sha256,
                jumlah_baris,
                ukuran: u64::try_from(ukuran_byte).unwrap_or(0),
                rentang_kode_transaksi: None,
                kunci_hmac_versi: versi
                    .and_then(|v| VersiKunciHmac::baru(v).ok())
                    .ok_or(GalatRestore::Tidak("manifest_tanpa_versi_kunci"))?,
            };
            let kunci = Arc::new(kunci);
            let baris = match &p.nik_hmac {
                None => {
                    // The whole object is read anyway: check it is the object the manifest describes (digest, size, rows,
                    // key version) before a single row is restored from it.
                    Verifikasi::verifikasi(&*self.penyimpan, &ringkasan)
                        .await
                        .map_err(|e| {
                            if e.sementara() {
                                GalatRestore::Arsip(GalatArsip::Penyimpanan(e.to_string()))
                            } else {
                                GalatRestore::Tidak("objek_tidak_cocok_manifest")
                            }
                        })?;
                    BacaArsip::baca_semua(Arc::clone(&self.penyimpan), kunci, &*self.pembungkus)
                        .await?
                }
                Some(semua) => {
                    // Only the HMACs made with the key version of this object can match its rows.
                    let milik: Vec<&str> = semua
                        .iter()
                        .filter(|(v, _)| Some(*v) == versi)
                        .map(|(_, h)| h.as_str())
                        .collect();
                    if milik.is_empty() {
                        continue;
                    }
                    // Cheap check on this path (footer and matching row groups only): the object has the size the manifest
                    // recorded. A different object under the key (replaced, truncated) is refused here.
                    match self.penyimpan.head(&kunci).await? {
                        Some(u) if u == ringkasan.ukuran => {}
                        Some(_) => return Err(GalatRestore::Tidak("objek_tidak_cocok_manifest")),
                        None => return Err(GalatRestore::Tidak("objek_tidak_cocok_manifest")),
                    }
                    let (baris, _dibaca) = BacaArsip::cari(
                        Arc::clone(&self.penyimpan),
                        kunci,
                        &SaringanNik::baru(milik),
                        &*self.pembungkus,
                    )
                    .await?;
                    baris
                }
            };
            jumlah += i64::try_from(baris.len()).unwrap_or(i64::MAX);
            self.simpan(p.restore_id, &baris).await?;
        }
        self.selesaikan(p, jumlah).await
    }

    /// Copy the rows of one object into `arsip_pulih` in one transaction, in chunks of [`BARIS_PER_INSERT`].
    async fn simpan(&self, restore_id: Uuid, baris: &[BarisArsip]) -> Result<(), GalatRestore> {
        if baris.is_empty() {
            return Ok(());
        }
        let mut tx = self.pool.begin().await?;
        for potong in baris.chunks(BARIS_PER_INSERT) {
            let mut larik = Vec::with_capacity(potong.len());
            for b in potong {
                larik.push(Value::Object(baris_ke_json(b, restore_id)?));
            }
            sqlx::query(
                "INSERT INTO arsip_pulih.transaction_log
                 SELECT r.* FROM jsonb_array_elements($1::jsonb) e,
                      jsonb_populate_record(NULL::arsip_pulih.transaction_log, e.value) r
                 ON CONFLICT DO NOTHING",
            )
            .bind(Value::Array(larik))
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// The audit row and the move to `siap`, in one transaction. A request that is no longer `berjalan` (another
    /// worker finished it) leaves nothing behind.
    async fn selesaikan(&self, p: &Permintaan, jumlah: i64) -> Result<(), GalatRestore> {
        let alasan = Alasan::baru(p.alasan.clone())
            .map_err(|_| GalatRestore::Tidak("alasan_tidak_valid"))?;
        let mut tx = self.pool.begin().await?;
        let ubah = sqlx::query(
            "UPDATE arsip_restore_permintaan
                SET status = 'siap', siap_at = now(), jumlah_baris_pulih = $2, error_terakhir = NULL,
                    kedaluwarsa_at = now() + make_interval(days => fn_konfigurasi_int('restore_masa_berlaku_hari', 14))
              WHERE restore_id = $1 AND status = 'berjalan'",
        )
        .bind(p.restore_id)
        .bind(jumlah)
        .execute(&mut *tx)
        .await?;
        if ubah.rows_affected() != 1 {
            tx.rollback().await?;
            return Ok(());
        }
        let mut penulis = Penulis::baru(&mut tx);
        penulis
            .catat_akses(
                AksesBaru::berhasil(
                    Pelaku::baru(p.diminta_oleh, Peran::Auditor),
                    Aksi::RestoreArsip,
                )
                .dari_arsip(p.restore_id)
                .dengan_alasan(alasan)
                .dengan_jumlah_record(jumlah)
                .dengan_sumber_ip("internal")
                .dengan_sesi("restore-worker"),
            )
            .await?;
        tx.commit().await?;
        Ok(())
    }
}

/// `[{"versi": 1, "hmac": "..."}]` as the admin API stores it.
fn baca_hmac(j: &Value) -> Result<Vec<(i32, String)>, GalatRestore> {
    let larik = j
        .as_array()
        .ok_or(GalatRestore::Tidak("filter_nik_tidak_valid"))?;
    larik
        .iter()
        .map(|e| {
            let versi = e
                .get("versi")
                .and_then(Value::as_i64)
                .and_then(|v| i32::try_from(v).ok());
            let hmac = e.get("hmac").and_then(Value::as_str);
            match (versi, hmac) {
                (Some(v), Some(h)) => Ok((v, h.to_owned())),
                _ => Err(GalatRestore::Tidak("filter_nik_tidak_valid")),
            }
        })
        .collect()
}

/// One archive row as the JSON object `jsonb_populate_record` fills `arsip_pulih.transaction_log` from: the payload
/// (the row without `nik`) plus the NIK and the restore it belongs to.
fn baris_ke_json(b: &BarisArsip, restore_id: Uuid) -> Result<Map<String, Value>, GalatRestore> {
    let payload = b
        .payload
        .as_ref()
        .ok_or(GalatRestore::Tidak("payload_arsip_kosong"))?;
    let Value::Object(mut obj) = serde_json::from_str::<Value>(payload.expose())
        .map_err(|_| GalatRestore::Tidak("payload_arsip_rusak"))?
    else {
        return Err(GalatRestore::Tidak("payload_arsip_rusak"));
    };
    let nik = b.nik.as_ref().map_or(Value::Null, |n| {
        Value::String(n.expose().utuh().expose().to_string())
    });
    obj.insert("nik".to_owned(), nik);
    obj.insert(
        "restore_id".to_owned(),
        Value::String(restore_id.to_string()),
    );
    Ok(obj)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kode_galat_adalah_kosakata_tetap() {
        assert_eq!(
            GalatRestore::Tidak("kunci_objek_tidak_cocok").kode(),
            "kunci_objek_tidak_cocok"
        );
        assert_eq!(
            GalatRestore::Arsip(GalatArsip::DekSalah).kode(),
            "kek_tidak_membuka"
        );
        assert_eq!(
            GalatRestore::Arsip(GalatArsip::Penyimpanan("x".into())).kode(),
            "penyimpanan_gagal"
        );
    }

    #[test]
    fn filter_nik_dibaca_dan_yang_rusak_ditolak() {
        let ok = serde_json::json!([{"versi": 1, "hmac": "aa"}, {"versi": 2, "hmac": "bb"}]);
        assert_eq!(
            baca_hmac(&ok).unwrap(),
            vec![(1, "aa".to_owned()), (2, "bb".to_owned())]
        );
        assert!(baca_hmac(&serde_json::json!({"versi": 1})).is_err());
        assert!(baca_hmac(&serde_json::json!([{"versi": "1", "hmac": "aa"}])).is_err());
    }
}
