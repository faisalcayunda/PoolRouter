//! Dukungan bersama uji arsip dan restore (BE-4): fixture `transaction_log`, penyimpan yang bisa digagalkan, dan
//! pembungkus KEK uji. Data sintetis saja: NIK berawalan `00`, tanpa secret nyata.
//!
//! Fixture ditulis sebagai superuser dengan `session_replication_role = replica` di dalam satu transaksi, sehingga
//! baris `transaction_log` tidak butuh `request`, client, endpoint, dan pool yang sungguhan (FK dan trigger tidak
//! jalan untuk sesi itu saja). Job dan restore berjalan di pool peran produksinya (`pr_job_arsip`, `pr_restore`),
//! jadi grant ikut teruji.
#![allow(dead_code)] // dipakai sebagian oleh tiap biner uji

use std::future::Future;
use std::ops::Range;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use chrono::NaiveDate;
use poolrouter_core::arsip::{
    GalatArsip, KunciObjek, Memori, PembacaArsip, PembungkusDek, PembungkusKekAwal, PenyimpanArsip,
};
use poolrouter_core::nik_hmac::KunciNikHmac;
use sqlx::{PgPool, Row};
use uuid::Uuid;

pub const KEK_UJI: &str = "1111111111111111111111111111111111111111111111111111111111111111";
pub const KEK_LAIN: &str = "2222222222222222222222222222222222222222222222222222222222222222";
pub const KUNCI_NIK_UJI: &str = "kunci-hmac-nik-uji-sintetis-dengan-panjang-cukup";
pub const NIK_A: &str = "0000000000000101";
pub const NIK_B: &str = "0000000000000102";
pub const NIK_C: &str = "0000000000000103";
pub const NIK_TIDAK_ADA: &str = "0000000000000199";

pub fn env(nama: &str) -> String {
    std::env::var(nama)
        .unwrap_or_else(|_| panic!("{nama} belum diset; jalankan lewat `make -C backend uji-pg`"))
}

pub async fn pool(url: &str) -> PgPool {
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(6)
        .connect(url)
        .await
        .expect("koneksi PostgreSQL uji")
}

pub fn pembungkus(kek: &str) -> Arc<dyn PembungkusDek> {
    Arc::new(PembungkusKekAwal::dari_isi_kek(kek).expect("KEK uji"))
}

pub fn kunci_nik() -> Arc<KunciNikHmac> {
    Arc::new(KunciNikHmac::dari_secret(KUNCI_NIK_UJI).expect("kunci HMAC uji"))
}

/// Nilai counter `nama{hasil="..."}` dari keluaran `/metrics`; 0 bila serinya belum ada.
pub fn hitung_metrik(keluaran: &str, nama: &str, hasil: &str) -> u64 {
    let awalan = format!(r#"{nama}{{hasil="{hasil}"}} "#);
    keluaran
        .lines()
        .find_map(|l| l.strip_prefix(&awalan))
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(0)
}

type Kotak<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// [`Memori`] yang bisa digagalkan: tulis gagal, tulis rusak (objek terpotong, seperti upload yang putus), baca
/// gagal. Menghitung berapa kali objek ditulis.
#[derive(Clone)]
pub struct Penyimpan {
    pub dalam: Memori,
    pub gagal_tulis: Arc<AtomicBool>,
    pub tulis_rusak: Arc<AtomicBool>,
    pub gagal_baca: Arc<AtomicBool>,
    pub jumlah_tulis: Arc<AtomicUsize>,
}

impl Penyimpan {
    pub fn baru() -> Self {
        Self {
            dalam: Memori::baru(),
            gagal_tulis: Arc::new(AtomicBool::new(false)),
            tulis_rusak: Arc::new(AtomicBool::new(false)),
            gagal_baca: Arc::new(AtomicBool::new(false)),
            jumlah_tulis: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn tulis(&self) -> usize {
        self.jumlah_tulis.load(Ordering::SeqCst)
    }
}

impl PenyimpanArsip for Penyimpan {
    fn put<'a>(&'a self, kunci: &'a KunciObjek, isi: Vec<u8>) -> Kotak<'a, Result<(), GalatArsip>> {
        Box::pin(async move {
            if self.gagal_tulis.load(Ordering::SeqCst) {
                return Err(GalatArsip::Penyimpanan("gagal tulis (uji)".to_owned()));
            }
            self.jumlah_tulis.fetch_add(1, Ordering::SeqCst);
            let isi = if self.tulis_rusak.load(Ordering::SeqCst) {
                isi[..isi.len() / 2].to_vec()
            } else {
                isi
            };
            self.dalam.put(kunci, isi).await
        })
    }
}

impl PembacaArsip for Penyimpan {
    fn get_range<'a>(
        &'a self,
        kunci: &'a KunciObjek,
        range: Range<u64>,
    ) -> Kotak<'a, Result<Vec<u8>, GalatArsip>> {
        Box::pin(async move {
            if self.gagal_baca.load(Ordering::SeqCst) {
                return Err(GalatArsip::Penyimpanan("gagal baca (uji)".to_owned()));
            }
            self.dalam.get_range(kunci, range).await
        })
    }

    fn head<'a>(&'a self, kunci: &'a KunciObjek) -> Kotak<'a, Result<Option<u64>, GalatArsip>> {
        Box::pin(async move {
            if self.gagal_baca.load(Ordering::SeqCst) {
                return Err(GalatArsip::Penyimpanan("gagal baca (uji)".to_owned()));
            }
            self.dalam.head(kunci).await
        })
    }
}

/// Satu baris `transaction_log` fixture.
#[derive(Clone)]
pub struct BarisUji {
    pub nik: Option<&'static str>,
    /// `None` = percobaan yang belum selesai (`status_akses IS NULL`): tidak ikut arsip.
    pub status: Option<&'static str>,
    /// Ditahan item data balikan yang belum diterima (H-02): tetap online sesudah arsip.
    pub tahan_balikan: bool,
}

impl BarisUji {
    pub fn selesai(nik: &'static str) -> Self {
        Self {
            nik: Some(nik),
            status: Some("berhasil"),
            tahan_balikan: false,
        }
    }
    pub fn tanpa_nik() -> Self {
        Self {
            nik: None,
            status: Some("berhasil"),
            tahan_balikan: false,
        }
    }
    pub fn tertunda(nik: &'static str) -> Self {
        Self {
            nik: Some(nik),
            status: None,
            tahan_balikan: false,
        }
    }
    pub fn ditahan(nik: &'static str) -> Self {
        Self {
            nik: Some(nik),
            status: Some("berhasil"),
            tahan_balikan: true,
        }
    }
}

pub struct Uji {
    pub su: PgPool,
    pub job: PgPool,
    pub restore: PgPool,
    pub provider: Uuid,
    pub lain: Uuid,
}

impl Uji {
    /// Dua provider sintetis (satu untuk diarsip, satu pembanding) dan tiga pool di tiga peran.
    pub async fn baru() -> Self {
        let su = pool(&env("POOLROUTER_TEST_DATABASE_URL_SU")).await;
        let job = pool(&env("POOLROUTER_TEST_DATABASE_URL_JOB_ARSIP")).await;
        let restore = pool(&env("POOLROUTER_TEST_DATABASE_URL_RESTORE")).await;
        let provider = Uuid::now_v7();
        let lain = Uuid::now_v7();
        for (id, nama) in [(provider, "arsip"), (lain, "arsip-lain")] {
            sqlx::query("INSERT INTO provider (provider_id, nama, data_balikan_aktif) VALUES ($1, $2, false)")
                .bind(id)
                .bind(format!("uji-{nama}-{id}"))
                .execute(&su)
                .await
                .expect("provider uji");
        }
        Self {
            su,
            job,
            restore,
            provider,
            lain,
        }
    }

    /// Tanggal WIB `hari_lalu` hari yang lalu.
    pub async fn tanggal(&self, hari_lalu: i32) -> NaiveDate {
        sqlx::query_scalar("SELECT (now() AT TIME ZONE 'Asia/Jakarta')::date - $1::int")
            .bind(hari_lalu)
            .fetch_one(&self.su)
            .await
            .expect("tanggal")
    }

    /// Isi `provider` pada tanggal itu dengan `baris`; mengembalikan `kode_transaksi` tiap baris, berurutan.
    pub async fn isi(&self, provider: Uuid, hari_lalu: i32, baris: &[BarisUji]) -> Vec<Uuid> {
        let mut tx = self.su.begin().await.expect("tx");
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut *tx)
            .await
            .expect("replica");
        let mut kode = Vec::new();
        for (i, b) in baris.iter().enumerate() {
            let id = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id,
                    downstream_endpoint_id, provider_config_version, endpoint_config_version, nik, requested_at,
                    status_akses, log_mode, request_payload, response_payload, worker_id)
                 VALUES ($1, $2, 1, $3, $4, $5, $6, 1, 1, $7,
                    (((now() AT TIME ZONE 'Asia/Jakarta')::date - $8::int)::timestamp + interval '10 hours' + ($9::int * interval '1 minute')) AT TIME ZONE 'Asia/Jakarta',
                    $10, 'full_payload', $11::jsonb, $12::jsonb, 'w-uji')",
            )
            .bind(id)
            .bind(Uuid::now_v7())
            .bind(provider)
            .bind(Uuid::now_v7())
            .bind(Uuid::now_v7())
            .bind(Uuid::now_v7())
            .bind(b.nik)
            .bind(hari_lalu)
            .bind(i32::try_from(i).unwrap_or(0))
            .bind(b.status)
            .bind(format!(r#"{{"ke":"provider","nomor":{i}}}"#))
            .bind(format!(r#"{{"hasil":"ok","nomor":{i}}}"#))
            .execute(&mut *tx)
            .await
            .expect("baris log uji");
            if b.tahan_balikan {
                let batch = Uuid::now_v7();
                sqlx::query(
                    "INSERT INTO data_balikan_batch (batch_id, provider_id, pemicu, periode_mulai_at, periode_selesai_at, jumlah_item, status,
                        jadwal_kirim_at, payload_hash, config_ref_version)
                     VALUES ($1, $2, 'periode', now(), now(), 1, 'disusun', now(), repeat('b', 64), 1)",
                )
                .bind(batch)
                .bind(provider)
                .execute(&mut *tx)
                .await
                .expect("batch uji");
                sqlx::query(
                    "INSERT INTO data_balikan_item (batch_id, request_id, kode_transaksi, nik, field_input, field_metadata, requested_at)
                     SELECT $1, request_id, kode_transaksi, nik, '{}', '{}', requested_at FROM transaction_log WHERE kode_transaksi = $2",
                )
                .bind(batch)
                .bind(id)
                .execute(&mut *tx)
                .await
                .expect("item uji");
            }
            kode.push(id);
        }
        tx.commit().await.expect("commit fixture");
        kode
    }

    /// Kode transaksi yang masih ada online untuk `provider`.
    pub async fn online(&self, provider: Uuid) -> Vec<Uuid> {
        sqlx::query_scalar("SELECT kode_transaksi FROM transaction_log WHERE provider_id = $1 ORDER BY kode_transaksi")
            .bind(provider)
            .fetch_all(&self.su)
            .await
            .expect("baris online")
    }

    /// `(status, jumlah_baris, jumlah_dikecualikan_h02, objek_kunci)` dari manifest satu unit.
    pub async fn manifest(
        &self,
        provider: Uuid,
        tanggal: NaiveDate,
    ) -> Option<(String, i64, i32, String)> {
        sqlx::query("SELECT status, jumlah_baris, jumlah_dikecualikan_h02, objek_kunci FROM arsip_manifest WHERE tabel_sumber = 'transaction_log' AND provider_id = $1 AND tanggal_wib = $2")
            .bind(provider)
            .bind(tanggal)
            .fetch_optional(&self.su)
            .await
            .expect("manifest")
            .map(|r| {
                (
                    r.get("status"),
                    r.get("jumlah_baris"),
                    r.get("jumlah_dikecualikan_h02"),
                    r.get("objek_kunci"),
                )
            })
    }

    /// Bersihkan semua yang dibuat fixture, juga yang sudah dipindah ke `arsip_pulih` dan audit restore.
    pub async fn bersihkan(&self) {
        let mut tx = self.su.begin().await.expect("tx");
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut *tx)
            .await
            .expect("replica");
        for sql in [
            "DELETE FROM arsip_pulih.transaction_log WHERE restore_id IN (SELECT restore_id FROM arsip_restore_permintaan WHERE provider_id = ANY($1))",
            "DELETE FROM audit_akses WHERE target_restore_id IN (SELECT restore_id FROM arsip_restore_permintaan WHERE provider_id = ANY($1))",
            "DELETE FROM arsip_restore_permintaan WHERE provider_id = ANY($1)",
            "DELETE FROM data_balikan_item WHERE batch_id IN (SELECT batch_id FROM data_balikan_batch WHERE provider_id = ANY($1))",
            "DELETE FROM data_balikan_batch WHERE provider_id = ANY($1)",
            "DELETE FROM arsip_lepas_catatan WHERE manifest_id IN (SELECT manifest_id FROM arsip_manifest WHERE provider_id = ANY($1))",
            "DELETE FROM arsip_manifest WHERE provider_id = ANY($1)",
            "DELETE FROM transaction_log WHERE provider_id = ANY($1)",
            "DELETE FROM provider WHERE provider_id = ANY($1)",
        ] {
            sqlx::query(sql)
                .bind(vec![self.provider, self.lain])
                .execute(&mut *tx)
                .await
                .unwrap_or_else(|e| panic!("bersihkan gagal ({sql}): {e}"));
        }
        tx.commit().await.expect("commit bersih");
    }
}
