//! Penjadwal controller arsip log `transaction_log` (ADR-0006 bagian 8, BE-4).
//!
//! Seperti penjadwal balikan, controller hanya **menerbitkan** `provider_id` (kali ini ke `pr.jobs.arsip`): antrean
//! hanya membawa satu UUID. Provider diterbitkan bila ada satuan (provider, tanggal WIB) yang sudah lewat jendela
//! online (`fn_arsip_batas_tanggal`, retensi 90 hari [asumsi Q-02]) dan belum selesai diarsipkan:
//!
//! - baris selesai yang belum bertanda `archived_at`, atau
//! - manifest yang belum selesai (`ditulis`, `terverifikasi`, `gagal_verifikasi`), yang barisnya mungkin sudah bertanda
//!   `archived_at` sehingga cabang pertama tidak melihatnya.
//!
//! Provider juga diterbitkan bila unit `online_dihapus`-nya punya baris yang dulu ditahan data balikan dan sekarang boleh
//! dilepas (`fn_arsip_lepas_kandidat`, lihat [`provider_lepas_kandidat`]). Controller hanya membaca daftar itu; yang menghapus
//! tetap worker di jalur arsip (`JobArsip::lepas_ditahan_provider`), jadi mematikan jalur arsip menghentikan semua hapus online.
//!
//! Tanggal yang manifestnya sudah `online_dihapus` atau `objek_dihapus` bukan kandidat: job tidak menulis untuknya, jadi
//! baris susulan di sana hanya akan membuat provider diterbitkan setiap 15 menit tanpa hasil. Pelaporannya (sekali per
//! proses) ada di worker (`JobArsip::unit_macet`).
//!
//! Worker (peran `pr_job_arsip`) menurunkan tanggal-tanggalnya sendiri, paling lama dulu, dan setiap langkahnya aman
//! diulang, jadi pesan ganda atau pesan yang hilang hanya menunda. Controller tidak membaca NIK maupun payload:
//! kolom yang ia pakai hanya `provider_id`, `requested_at`, `status_akses`, `archived_at`, dan empat kolom manifest.
//!
//! Satuan arsip itu harian, jadi kadensnya longgar. Seperti [`crate::balikan`], job ini menjaga jam terbit terakhirnya
//! sendiri dan melewati siklus scheduler yang belum genap [`INTERVAL_TERBIT`].

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use poolrouter_core::arsip::metrik::{HasilRestore, arsip_tertunda_hari, restore_dicatat};
use poolrouter_core::queue::{ANTREAN_ARSIP, JobPublisher};
use sqlx::PgPool;
use uuid::Uuid;

/// Kadens terbit. Provider yang masih punya satuan jatuh tempo diterbitkan lagi tiap interval ini; itulah jadwal coba
/// ulang worker bila satu satuan gagal.
pub const INTERVAL_TERBIT: Duration = Duration::from_secs(15 * 60);

pub struct ArsipJadwal<P> {
    pool: PgPool,
    publisher: P,
    terakhir: Mutex<Option<DateTime<Utc>>>,
}

impl<P> ArsipJadwal<P> {
    pub fn baru(pool: PgPool, publisher: P) -> Self {
        Self {
            pool,
            publisher,
            terakhir: Mutex::new(None),
        }
    }
}

impl<P> crate::jadwal::Pekerjaan for ArsipJadwal<P>
where
    P: JobPublisher + Send + Sync + 'static,
{
    fn nama(&self) -> &'static str {
        "arsip_jadwal"
    }

    fn jalankan(
        &self,
        sekarang: DateTime<Utc>,
    ) -> crate::jadwal::KotakFutur<'_, Result<bool, String>> {
        Box::pin(async move {
            {
                let mut terakhir = self.terakhir.lock().unwrap();
                if let Some(sebelumnya) = *terakhir
                    && sekarang - sebelumnya < chrono::Duration::from_std(INTERVAL_TERBIT).unwrap()
                {
                    return Ok(false);
                }
                *terakhir = Some(sekarang);
            }
            jalankan_siklus_arsip(&self.pool, &self.publisher).await
        })
    }
}

/// Satu provider yang punya satuan arsip jatuh tempo: tanggal WIB satuan tertuanya yang belum selesai, dan batas jendela
/// online saat kueri jalan (`fn_arsip_batas_tanggal`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JatuhTempo {
    pub provider_id: Uuid,
    pub tertua: NaiveDate,
    pub batas: NaiveDate,
}

impl JatuhTempo {
    /// Berapa hari satuan itu sudah lewat dari batas jendela (paling sedikit 1: satuan jatuh tempo bila tanggalnya < batas).
    pub fn hari_tertunda(&self) -> i64 {
        (self.batas - self.tertua).num_days()
    }
}

/// Provider yang punya satuan arsip jatuh tempo, urut `provider_id`, dengan tanggal tertuanya.
pub async fn jatuh_tempo(pool: &PgPool) -> Result<Vec<JatuhTempo>, sqlx::Error> {
    let baris: Vec<(Uuid, NaiveDate, NaiveDate)> = sqlx::query_as(
        "WITH batas AS (SELECT fn_arsip_batas_tanggal() AS tanggal)
         SELECT x.provider_id, min(x.d), (SELECT tanggal FROM batas) FROM (
           SELECT l.provider_id, (l.requested_at AT TIME ZONE 'Asia/Jakarta')::date AS d
             FROM transaction_log l, batas b
            WHERE l.status_akses IS NOT NULL AND l.archived_at IS NULL
              AND l.requested_at < (b.tanggal::timestamp AT TIME ZONE 'Asia/Jakarta')
              AND NOT EXISTS (
                SELECT 1 FROM arsip_manifest s
                 WHERE s.tabel_sumber = 'transaction_log' AND s.provider_id = l.provider_id
                   AND s.tanggal_wib = (l.requested_at AT TIME ZONE 'Asia/Jakarta')::date
                   AND s.status IN ('online_dihapus', 'objek_dihapus'))
           UNION ALL
           SELECT m.provider_id, m.tanggal_wib
             FROM arsip_manifest m, batas b
            WHERE m.tabel_sumber = 'transaction_log' AND m.tanggal_wib < b.tanggal
              AND m.status IN ('ditulis', 'terverifikasi', 'gagal_verifikasi')
         ) x
         GROUP BY x.provider_id
         ORDER BY x.provider_id",
    )
    .fetch_all(pool)
    .await?;
    Ok(baris
        .into_iter()
        .map(|(provider_id, tertua, batas)| JatuhTempo {
            provider_id,
            tertua,
            batas,
        })
        .collect())
}

/// Provider yang punya satuan arsip jatuh tempo, urut `provider_id`.
pub async fn provider_jatuh_tempo(pool: &PgPool) -> Result<Vec<Uuid>, sqlx::Error> {
    Ok(jatuh_tempo(pool)
        .await?
        .into_iter()
        .map(|j| j.provider_id)
        .collect())
}

/// Provider yang punya satuan `online_dihapus` dengan baris yang sekarang boleh dilepas (tadinya ditahan data balikan),
/// urut `provider_id`. Hanya id: tidak ada kunci objek, NIK, atau isi baris.
pub async fn provider_lepas_kandidat(pool: &PgPool) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT DISTINCT provider_id FROM fn_arsip_lepas_kandidat() ORDER BY provider_id",
    )
    .fetch_all(pool)
    .await
}

/// Kadens kedaluwarsa restore. Restore berlaku 14 hari, jadi menit-menitan sudah lebih dari cukup.
pub const INTERVAL_KEDALUWARSA_RESTORE: Duration = Duration::from_secs(10 * 60);

/// Paling banyak berapa restore yang dikedaluwarsakan dalam satu siklus (satu transaksi per restore).
const BATAS_KEDALUWARSA_PER_SIKLUS: i32 = 50;

/// Kedaluwarsa restore auditor (AR-07), dijalankan controller leader pada jadwalnya sendiri: baris `arsip_pulih` (Rahasia,
/// paling lama 14 hari) tidak boleh bergantung pada jalur arsip worker. Bila jalur itu dimatikan (`POOLROUTER_ARSIP_*`
/// kosong) loop restore worker tidak jalan, padahal restore yang sudah `siap` tetap menyimpan baris dan HMAC NIK.
/// Controller tidak membaca tabel permintaan: ia menerima id dari `fn_arsip_pulih_jatuh_tempo` dan memanggil
/// `fn_arsip_pulih_kedaluwarsa` yang sama dengan yang dipakai worker (idempoten; dua pemanggil bersamaan tidak
/// merusak apa pun).
pub struct RestoreKedaluwarsa {
    pool: PgPool,
    terakhir: Mutex<Option<DateTime<Utc>>>,
}

impl RestoreKedaluwarsa {
    pub fn baru(pool: PgPool) -> Self {
        Self {
            pool,
            terakhir: Mutex::new(None),
        }
    }
}

impl crate::jadwal::Pekerjaan for RestoreKedaluwarsa {
    fn nama(&self) -> &'static str {
        "restore_kedaluwarsa"
    }

    fn jalankan(
        &self,
        sekarang: DateTime<Utc>,
    ) -> crate::jadwal::KotakFutur<'_, Result<bool, String>> {
        Box::pin(async move {
            {
                let mut terakhir = self.terakhir.lock().unwrap();
                if let Some(sebelumnya) = *terakhir
                    && sekarang - sebelumnya
                        < chrono::Duration::from_std(INTERVAL_KEDALUWARSA_RESTORE).unwrap()
                {
                    return Ok(false);
                }
                *terakhir = Some(sekarang);
            }
            kedaluwarsakan_restore(&self.pool)
                .await
                .map(|n| n > 0)
                .map_err(|e| format!("kedaluwarsa restore: {e}"))
        })
    }
}

/// Kedaluwarsakan restore yang jatuh tempo (siap melewati masa berlakunya, gagal lebih dari 14 hari). Mengembalikan berapa
/// restore yang diproses.
pub async fn kedaluwarsakan_restore(pool: &PgPool) -> Result<usize, sqlx::Error> {
    let id: Vec<Uuid> = sqlx::query_scalar("SELECT fn_arsip_pulih_jatuh_tempo($1)")
        .bind(BATAS_KEDALUWARSA_PER_SIKLUS)
        .fetch_all(pool)
        .await?;
    for restore_id in &id {
        sqlx::query_scalar::<_, i64>("SELECT fn_arsip_pulih_kedaluwarsa($1)")
            .bind(restore_id)
            .fetch_one(pool)
            .await?;
        // One per restore, after its transaction committed (the worker loop counts the same outcome for the ones it expires).
        restore_dicatat(HasilRestore::Kedaluwarsa, 1);
    }
    Ok(id.len())
}

/// Satu siklus: terbitkan satu pesan per provider yang punya satuan jatuh tempo atau baris yang boleh dilepas. `true` bila ada
/// yang diterbitkan. Juga menerbitkan gauge `poolrouter_arsip_tertunda_hari`: umur (hari) satuan jatuh tempo tertua yang belum
/// selesai di semua provider, 0 bila tidak ada.
///
/// Standby tidak pernah masuk sini: [`crate::jadwal::satu_siklus`] memeriksa `Leader::masih_leader` sebelum
/// menjalankan `pekerjaan` apa pun.
pub async fn jalankan_siklus_arsip<P>(pool: &PgPool, publisher: &P) -> Result<bool, String>
where
    P: JobPublisher,
{
    let tempo = jatuh_tempo(pool)
        .await
        .map_err(|e| format!("baca satuan arsip: {e}"))?;
    arsip_tertunda_hari(
        tempo
            .iter()
            .map(JatuhTempo::hari_tertunda)
            .max()
            .unwrap_or(0),
    );
    terbitkan_provider(publisher, &tempo, provider_lepas_kandidat(pool).await).await
}

/// Kelas galat untuk log: kode SQLSTATE untuk galat dari server, selain itu nama jenisnya. Tidak pernah memuat pesan galat.
fn kelas_galat(e: &sqlx::Error) -> String {
    match e {
        sqlx::Error::Database(d) => format!("sqlstate:{}", d.code().as_deref().unwrap_or("?")),
        sqlx::Error::Io(_) | sqlx::Error::Tls(_) => "io".to_owned(),
        sqlx::Error::PoolTimedOut | sqlx::Error::PoolClosed => "pool".to_owned(),
        _ => "lainnya".to_owned(),
    }
}

/// Menerbitkan satu pesan per provider: yang punya satuan jatuh tempo (`tempo`) ditambah yang punya baris untuk dilepas
/// (`lepas`). Daftar pelepasan hanya tambahan: gagal membacanya tidak boleh menghentikan penerbitan arsip biasa, jadi satu
/// log dengan kelas galatnya (tanpa pesan galat) lalu siklus jalan terus dengan provider jatuh tempo saja.
async fn terbitkan_provider<P>(
    publisher: &P,
    tempo: &[JatuhTempo],
    lepas: Result<Vec<Uuid>, sqlx::Error>,
) -> Result<bool, String>
where
    P: JobPublisher,
{
    let mut provider: BTreeSet<Uuid> = tempo.iter().map(|j| j.provider_id).collect();
    match lepas {
        Ok(ids) => provider.extend(ids),
        Err(e) => tracing::warn!(
            kelas = kelas_galat(&e),
            "daftar pelepasan baris tahanan arsip tidak terbaca; siklus lanjut dengan satuan jatuh tempo saja"
        ),
    }
    let mut ada = false;
    for pid in provider {
        publisher
            .publish(ANTREAN_ARSIP, pid)
            .await
            .map_err(|e| e.to_string())?;
        ada = true;
    }
    Ok(ada)
}

#[cfg(test)]
mod uji {
    use super::*;
    use std::sync::{Arc, Mutex as StdMutex};

    struct PublisherTiruan(Arc<StdMutex<Vec<(String, Uuid)>>>);

    impl JobPublisher for PublisherTiruan {
        async fn publish(
            &self,
            queue: &str,
            request_id: Uuid,
        ) -> Result<(), poolrouter_core::queue::QueueError> {
            self.0.lock().unwrap().push((queue.to_owned(), request_id));
            Ok(())
        }
    }

    #[tokio::test]
    async fn siklus_yang_belum_genap_interval_dilewati_tanpa_menyentuh_database() {
        // Pool lazy tidak pernah membuka koneksi sampai dipakai: hanya gerbang kadens yang diuji.
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://x:x@localhost/x")
            .unwrap();
        let pesan = Arc::new(StdMutex::new(Vec::new()));
        let jadwal = ArsipJadwal::baru(pool, PublisherTiruan(pesan.clone()));
        let t0 = Utc::now();
        *jadwal.terakhir.lock().unwrap() = Some(t0);
        let hasil = <ArsipJadwal<PublisherTiruan> as crate::jadwal::Pekerjaan>::jalankan(
            &jadwal,
            t0 + chrono::Duration::minutes(5),
        )
        .await;
        assert_eq!(hasil, Ok(false));
        assert!(pesan.lock().unwrap().is_empty());
    }

    fn tempo(provider_id: Uuid) -> JatuhTempo {
        let hari = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        JatuhTempo {
            provider_id,
            tertua: hari,
            batas: hari + chrono::Duration::days(3),
        }
    }

    #[tokio::test]
    async fn daftar_pelepasan_yang_gagal_tidak_menghentikan_penerbitan_arsip_biasa() {
        let pesan = Arc::new(StdMutex::new(Vec::new()));
        let publisher = PublisherTiruan(pesan.clone());
        let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
        let hasil = terbitkan_provider(
            &publisher,
            &[tempo(a), tempo(b)],
            Err(sqlx::Error::PoolTimedOut),
        )
        .await;
        assert_eq!(
            hasil,
            Ok(true),
            "siklus tidak boleh gagal karena daftar pelepasan"
        );
        let mut terbit: Vec<Uuid> = pesan.lock().unwrap().iter().map(|(_, p)| *p).collect();
        terbit.sort();
        let mut diharapkan = vec![a, b];
        diharapkan.sort();
        assert_eq!(terbit, diharapkan, "provider jatuh tempo tetap diterbitkan");
    }

    #[tokio::test]
    async fn daftar_pelepasan_yang_berhasil_ditambahkan_tanpa_dobel() {
        let pesan = Arc::new(StdMutex::new(Vec::new()));
        let publisher = PublisherTiruan(pesan.clone());
        let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
        let hasil = terbitkan_provider(&publisher, &[tempo(a)], Ok(vec![a, b])).await;
        assert_eq!(hasil, Ok(true));
        assert_eq!(
            pesan.lock().unwrap().len(),
            2,
            "a sekali walau dua alasan, b dari pelepasan"
        );
        assert_eq!(
            terbitkan_provider(&publisher, &[], Ok(vec![])).await,
            Ok(false)
        );
    }
}
