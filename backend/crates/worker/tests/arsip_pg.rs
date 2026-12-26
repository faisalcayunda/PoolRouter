//! Job arsip `transaction_log` terhadap PostgreSQL sungguhan (BE-4, ADR-0006 bagian 8).
//!
//! Dijalankan oleh `make -C backend uji-pg` (dan `uji-pg-worker`). Job berjalan di pool `pr_job_arsip`, peran
//! produksinya; fixture ditulis sebagai superuser. Penyimpanan adalah `Memori` dalam pembungkus yang bisa digagalkan,
//! jadi hanya sisi S3 yang diganti: urutan langkah, manifest, hapus online, dan grant diuji sungguhan. Adapter S3
//! diuji terpisah terhadap MinIO (`arsip_s3.rs`). Data sintetis saja.
//!
//! Inti yang diuji: tidak ada baris online yang terhapus tanpa objek terverifikasi, pada crash di setiap langkah,
//! dan jalan ulang selalu konvergen tanpa menimpa objek yang sudah menjadi arsip.

mod arsip_bahan;

use std::sync::Arc;

use poolrouter_core::admin::Nik;
use poolrouter_core::arsip::{
    BacaArsip, GalatSidikKek, KunciObjek, PembacaArsip, VersiKunciHmac, pastikan_sidik_kek,
};
use poolrouter_core::nik_hmac::{
    GalatSidik, KunciNikHmac, nik_hmac, nik_hmac_tanpa_nik, pastikan_sidik,
};
use poolrouter_worker::arsip::{AlasanLewat, GalatJob, HasilUnit, JobArsip, Langkah};
use uuid::Uuid;

use arsip_bahan::{
    BarisUji, KEK_LAIN, KEK_UJI, NIK_A, NIK_B, NIK_C, Penyimpan, Uji, hitung_metrik, kunci_nik,
    pembungkus,
};

const HARI_LALU: i32 = 120;

fn job(u: &Uji, p: &Penyimpan) -> JobArsip {
    JobArsip::baru(
        u.job.clone(),
        Arc::new(p.clone()),
        pembungkus(KEK_UJI),
        kunci_nik(),
    )
}

/// Enam baris pada satu hari: empat selesai (satu tanpa NIK), satu tertunda, satu ditahan data balikan.
fn bahan() -> Vec<BarisUji> {
    vec![
        BarisUji::selesai(NIK_A),
        BarisUji::selesai(NIK_B),
        BarisUji::selesai(NIK_A),
        BarisUji::tanpa_nik(),
        BarisUji::tertunda(NIK_C),
        BarisUji::ditahan(NIK_C),
    ]
}

#[tokio::test]
#[ignore]
async fn unit_selesai_menyimpan_objek_terverifikasi_dan_menghapus_baris_online() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    let tanggal = u.tanggal(HARI_LALU).await;
    let kode = u.isi(u.provider, HARI_LALU, &bahan()).await;
    let kode_lain = u.isi(u.lain, HARI_LALU, &[BarisUji::selesai(NIK_A)]).await;
    let kode_baru = u.isi(u.provider, 5, &[BarisUji::selesai(NIK_A)]).await;

    let hasil = job(&u, &p)
        .jalankan_provider(u.provider)
        .await
        .expect("daftar unit");
    assert_eq!(hasil.len(), 1, "satu tanggal jatuh tempo");
    assert_eq!(hasil[0].0, tanggal);
    assert_eq!(
        hasil[0].1.as_ref().expect("unit"),
        &HasilUnit::Selesai {
            baris: 5,
            dihapus: 4
        },
        "lima baris selesai diarsipkan, satu ditahan data balikan tetap online"
    );

    // online: the pending row, the held row, the recent row, the other provider
    let sisa = u.online(u.provider).await;
    assert!(sisa.contains(&kode[4]) && sisa.contains(&kode[5]) && sisa.contains(&kode_baru[0]));
    assert_eq!(
        sisa.len(),
        3,
        "baris yang tersisa: tertunda, ditahan, dan yang masih di jendela online"
    );
    assert_eq!(
        u.online(u.lain).await,
        kode_lain,
        "provider lain tidak tersentuh"
    );

    let (status, jumlah, h02, objek) = u.manifest(u.provider, tanggal).await.expect("manifest");
    assert_eq!((status.as_str(), jumlah, h02), ("online_dihapus", 5, 1));
    // the object key carries an attempt id and belongs to the unit
    assert!(
        objek.starts_with(&format!(
            "arsip/transaction_log/provider={}/tanggal={tanggal}/harian-",
            u.provider
        )) && objek.ends_with(".parquet"),
        "{objek}"
    );
    KunciObjek::dari_manifest(&u.provider.to_string(), &tanggal.to_string(), &objek)
        .expect("kunci di manifest milik unit");
    // the rows of the object are marked archived at the same moment as they were verified
    let ditandai: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM transaction_log WHERE provider_id = $1 AND archived_at IS NOT NULL",
    )
    .bind(u.provider)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(
        ditandai, 1,
        "hanya baris yang ditahan masih online dan bertanda arsip"
    );

    // the object holds what the job says: keyed pseudonyms, the whole row as payload, no unkeyed digest
    let kunci = Arc::new(
        KunciObjek::dari_manifest(&u.provider.to_string(), &tanggal.to_string(), &objek).unwrap(),
    );
    let rows = BacaArsip::baca_semua(
        Arc::new(p.clone()),
        Arc::clone(&kunci),
        &*pembungkus(KEK_UJI),
    )
    .await
    .expect("objek terbaca dengan KEK-nya");
    assert_eq!(rows.len(), 5);
    let k = kunci_nik();
    let a = nik_hmac(&k, VersiKunciHmac::F1, &Nik::parse(NIK_A).unwrap()).unwrap();
    assert_eq!(
        rows.iter().filter(|r| r.nik_hmac == a).count(),
        2,
        "dua baris NIK A berbagi satu pseudonim berkunci"
    );
    let tanpa: Vec<_> = rows.iter().filter(|r| r.nik.is_none()).collect();
    assert_eq!(tanpa.len(), 1);
    assert_eq!(
        tanpa[0].nik_hmac,
        nik_hmac_tanpa_nik(&k, VersiKunciHmac::F1, &tanpa[0].kode_transaksi).unwrap()
    );
    for r in &rows {
        let payload: serde_json::Value =
            serde_json::from_str(r.payload.as_ref().unwrap().expose()).unwrap();
        assert_eq!(
            payload["kode_transaksi"],
            r.kode_transaksi.as_str(),
            "payload memuat seluruh baris"
        );
        assert!(
            payload.get("nik").is_none(),
            "NIK hanya di kolomnya sendiri yang tersegel"
        );
        assert_eq!(payload["log_mode"], "full_payload");
    }
    // the wrong KEK does not open it
    assert!(
        BacaArsip::baca_semua(Arc::new(p.clone()), kunci, &*pembungkus(KEK_LAIN))
            .await
            .is_err()
    );
    // the manifest holds the wrapped DEK, never plaintext key material
    let dek: Vec<u8> =
        sqlx::query_scalar("SELECT dek_terbungkus FROM arsip_manifest WHERE provider_id = $1")
            .bind(u.provider)
            .fetch_one(&u.su)
            .await
            .unwrap();
    assert!(dek.len() >= 60);

    u.bersihkan().await;
}

#[tokio::test]
#[ignore]
async fn crash_di_setiap_langkah_tidak_menghapus_tanpa_objek_terverifikasi_dan_jalan_ulang_konvergen()
 {
    let langkah = [
        Langkah::BarisDibaca,
        Langkah::ObjekDitulis,
        Langkah::ManifestDitulis,
        Langkah::ObjekDiperiksa,
        Langkah::ManifestTerverifikasi,
        Langkah::BarisDitandai,
    ];
    for l in langkah {
        let u = Uji::baru().await;
        let p = Penyimpan::baru();
        let tanggal = u.tanggal(HARI_LALU).await;
        let kode = u.isi(u.provider, HARI_LALU, &bahan()).await;
        let semua_awal = u.online(u.provider).await;
        assert_eq!(semua_awal.len(), kode.len());

        let mut mati = job(&u, &p);
        mati.henti_setelah = Some(l);
        let galat = mati
            .jalankan_unit(u.provider, tanggal)
            .await
            .expect_err("crash");
        assert!(
            matches!(galat, GalatJob::Dihentikan(x) if x == l),
            "{l:?}: {galat}"
        );

        // the invariant: not one row is gone, and the manifest is not online_dihapus
        assert_eq!(
            u.online(u.provider).await,
            semua_awal,
            "{l:?}: crash tidak boleh menghapus baris"
        );
        let m = u.manifest(u.provider, tanggal).await;
        match l {
            Langkah::BarisDibaca | Langkah::ObjekDitulis => {
                assert!(m.is_none(), "{l:?}: belum ada manifest")
            }
            Langkah::ManifestDitulis | Langkah::ObjekDiperiksa => {
                assert_eq!(m.as_ref().unwrap().0, "ditulis", "{l:?}");
            }
            Langkah::ManifestTerverifikasi | Langkah::BarisDitandai => {
                assert_eq!(m.as_ref().unwrap().0, "terverifikasi", "{l:?}");
            }
        }
        let tertulis_sebelum = p.tulis();
        let sebelum_diharapkan = if l == Langkah::BarisDibaca { 0 } else { 1 };
        assert_eq!(
            tertulis_sebelum, sebelum_diharapkan,
            "{l:?}: jumlah objek ditulis sebelum crash"
        );

        // rerun, no hook
        let hasil = job(&u, &p)
            .jalankan_unit(u.provider, tanggal)
            .await
            .unwrap_or_else(|e| panic!("{l:?}: jalan ulang gagal: {e}"));
        assert_eq!(
            hasil,
            HasilUnit::Selesai {
                baris: 5,
                dihapus: 4
            },
            "{l:?}"
        );
        // after a crash that left a manifest the object is checked, not written again
        // (ObjekDitulis: the object exists but no manifest names it, so the rerun writes its own, under a new key)
        let diharapkan_tulis = if l == Langkah::ObjekDitulis { 2 } else { 1 };
        assert_eq!(p.tulis(), diharapkan_tulis, "{l:?}: jumlah penulisan objek");
        let (status, jumlah, h02, _) = u.manifest(u.provider, tanggal).await.unwrap();
        assert_eq!(
            (status.as_str(), jumlah, h02),
            ("online_dihapus", 5, 1),
            "{l:?}"
        );
        assert_eq!(
            u.online(u.provider).await.len(),
            2,
            "{l:?}: tertunda dan ditahan tetap online"
        );
        let n_manifest: i64 =
            sqlx::query_scalar("SELECT count(*) FROM arsip_manifest WHERE provider_id = $1")
                .bind(u.provider)
                .fetch_one(&u.su)
                .await
                .unwrap();
        assert_eq!(n_manifest, 1, "{l:?}: satu manifest per unit");
        u.bersihkan().await;
    }
}

#[tokio::test]
#[ignore]
async fn penyimpanan_gagal_menulis_tidak_meninggalkan_manifest_dan_tidak_menghapus() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    let tanggal = u.tanggal(HARI_LALU).await;
    u.isi(u.provider, HARI_LALU, &bahan()).await;
    let awal = u.online(u.provider).await;

    p.gagal_tulis
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let galat = job(&u, &p)
        .jalankan_unit(u.provider, tanggal)
        .await
        .expect_err("tulis gagal");
    assert!(matches!(galat, GalatJob::Arsip(_)), "{galat}");
    assert!(u.manifest(u.provider, tanggal).await.is_none());
    assert_eq!(u.online(u.provider).await, awal);

    p.gagal_tulis
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let hasil = job(&u, &p)
        .jalankan_unit(u.provider, tanggal)
        .await
        .expect("pulih");
    assert_eq!(
        hasil,
        HasilUnit::Selesai {
            baris: 5,
            dihapus: 4
        }
    );
    u.bersihkan().await;
}

#[tokio::test]
#[ignore]
async fn objek_rusak_menandai_gagal_verifikasi_dan_menahan_baris_sampai_ditulis_ulang() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    let tanggal = u.tanggal(HARI_LALU).await;
    u.isi(u.provider, HARI_LALU, &bahan()).await;
    let awal = u.online(u.provider).await;

    p.tulis_rusak
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let galat = job(&u, &p)
        .jalankan_unit(u.provider, tanggal)
        .await
        .expect_err("objek terpotong");
    assert!(matches!(galat, GalatJob::Verifikasi(_)), "{galat}");
    let (status, ..) = u.manifest(u.provider, tanggal).await.unwrap();
    assert_eq!(status, "gagal_verifikasi");
    assert_eq!(
        u.online(u.provider).await,
        awal,
        "DQ-15: objek yang gagal diperiksa tidak melepas satu baris pun"
    );
    let id_manifest: Uuid =
        sqlx::query_scalar("SELECT manifest_id FROM arsip_manifest WHERE provider_id = $1")
            .bind(u.provider)
            .fetch_one(&u.su)
            .await
            .unwrap();

    p.tulis_rusak
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let hasil = job(&u, &p)
        .jalankan_unit(u.provider, tanggal)
        .await
        .expect("ditulis ulang");
    assert_eq!(
        hasil,
        HasilUnit::Selesai {
            baris: 5,
            dihapus: 4
        }
    );
    let id_baru: Uuid =
        sqlx::query_scalar("SELECT manifest_id FROM arsip_manifest WHERE provider_id = $1")
            .bind(u.provider)
            .fetch_one(&u.su)
            .await
            .unwrap();
    assert_eq!(
        id_manifest, id_baru,
        "manifest yang gagal diperbarui, bukan digandakan"
    );
    u.bersihkan().await;
}

#[tokio::test]
#[ignore]
async fn jalan_ulang_sesudah_selesai_tidak_menimpa_objek_walau_baris_baru_muncul() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    let tanggal = u.tanggal(HARI_LALU).await;
    u.isi(u.provider, HARI_LALU, &bahan()).await;
    let j = job(&u, &p);
    j.jalankan_unit(u.provider, tanggal).await.expect("selesai");
    let (_, _, _, objek) = u.manifest(u.provider, tanggal).await.unwrap();
    let kunci =
        KunciObjek::dari_manifest(&u.provider.to_string(), &tanggal.to_string(), &objek).unwrap();
    let ukuran = p.head(&kunci).await.unwrap().unwrap();
    let bytes = p.dalam.bytes_mentah(&kunci).unwrap();
    assert_eq!(p.tulis(), 1);

    // the same unit again: skipped, nothing written
    assert_eq!(
        j.jalankan_unit(u.provider, tanggal).await.unwrap(),
        HasilUnit::Dilewati(AlasanLewat::SudahSelesai)
    );
    assert_eq!(p.tulis(), 1);

    // a row dated in the closed day shows up late: the job reports it and leaves the archive alone
    u.isi(u.provider, HARI_LALU, &[BarisUji::selesai(NIK_B)])
        .await;
    let galat = j
        .jalankan_unit(u.provider, tanggal)
        .await
        .expect_err("baris baru");
    assert!(matches!(galat, GalatJob::Tidak(_)), "{galat}");
    assert_eq!(p.tulis(), 1, "objek yang sudah menjadi arsip tidak ditimpa");
    assert_eq!(p.dalam.bytes_mentah(&kunci).unwrap(), bytes);
    assert_eq!(p.head(&kunci).await.unwrap(), Some(ukuran));
    u.bersihkan().await;
}

#[tokio::test]
#[ignore]
async fn unit_di_dalam_jendela_online_dan_unit_yang_sedang_dikerjakan_dilewati() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    let j = job(&u, &p);
    // inside the window (100 days ago is online under the 90-day setting? no: 80 days is)
    let dekat = u.tanggal(80).await;
    u.isi(u.provider, 80, &[BarisUji::selesai(NIK_A)]).await;
    assert_eq!(
        j.jalankan_unit(u.provider, dekat).await.unwrap(),
        HasilUnit::Dilewati(AlasanLewat::DalamJendela)
    );
    assert!(u.manifest(u.provider, dekat).await.is_none());
    assert_eq!(p.tulis(), 0);

    // another worker holds the unit: the advisory lock excludes this one
    let tanggal = u.tanggal(HARI_LALU).await;
    u.isi(u.provider, HARI_LALU, &[BarisUji::selesai(NIK_A)])
        .await;
    let mut penahan = u.job.acquire().await.unwrap();
    let kunci = format!("arsip:{}:{tanggal}", u.provider);
    let dapat: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock(hashtextextended($1, 0))")
        .bind(&kunci)
        .fetch_one(&mut *penahan)
        .await
        .unwrap();
    assert!(dapat);
    assert_eq!(
        j.jalankan_unit(u.provider, tanggal).await.unwrap(),
        HasilUnit::Dilewati(AlasanLewat::SedangDikerjakan)
    );
    sqlx::query("SELECT pg_advisory_unlock(hashtextextended($1, 0))")
        .bind(&kunci)
        .execute(&mut *penahan)
        .await
        .unwrap();
    drop(penahan);
    assert!(matches!(
        j.jalankan_unit(u.provider, tanggal).await.unwrap(),
        HasilUnit::Selesai { .. }
    ));
    u.bersihkan().await;
}

/// B2: a worker that lost its advisory lock (its connection dropped) and kept running must not touch a unit another worker
/// finished in the meantime. The first worker has read the rows of a unit whose manifest says `gagal_verifikasi`; while it
/// stands still before its first write, its lock holder is killed and a second worker archives the unit to the end
/// (`online_dihapus`, rows deleted). The first worker then finds the manifest changed and stops: it writes no object,
/// and the manifest, the object of the second worker and the online table stay as the second worker left them.
#[tokio::test]
#[ignore]
async fn pekerja_yang_kehilangan_kunci_dan_menemukan_unit_selesai_berhenti_tanpa_menulis() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    let tanggal = u.tanggal(HARI_LALU).await;
    u.isi(u.provider, HARI_LALU, &bahan()).await;

    // the unit starts as gagal_verifikasi: a first attempt wrote a truncated object
    p.tulis_rusak.store(true, Ordering::SeqCst);
    let galat = job(&u, &p)
        .jalankan_unit(u.provider, tanggal)
        .await
        .expect_err("objek terpotong");
    assert!(matches!(galat, GalatJob::Verifikasi(_)), "{galat}");
    assert_eq!(
        u.manifest(u.provider, tanggal).await.unwrap().0,
        "gagal_verifikasi"
    );
    p.tulis_rusak.store(false, Ordering::SeqCst);
    let objek_sebelum = p.dalam.daftar_kunci().len();

    let penulisan_setelah_b = Arc::new(AtomicUsize::new(usize::MAX));
    let a = Arc::new(job(&u, &p));
    let mut b = job(&u, &p);
    {
        let su = u.su.clone();
        let a = Arc::clone(&a);
        let p = p.clone();
        let provider = u.provider;
        let catat = Arc::clone(&penulisan_setelah_b);
        b.sela = Some(Arc::new(move |l| {
            let (su, a, p, catat) = (su.clone(), Arc::clone(&a), p.clone(), Arc::clone(&catat));
            Box::pin(async move {
                if l != Langkah::BarisDibaca {
                    return;
                }
                // the lock holder loses its connection ...
                sqlx::query(
                    "SELECT pg_terminate_backend(pid) FROM pg_locks WHERE locktype = 'advisory' AND granted AND pid <> pg_backend_pid()",
                )
                .execute(&su)
                .await
                .expect("matikan pemegang kunci");
                for _ in 0..100 {
                    let sisa: i64 = sqlx::query_scalar(
                        "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND granted AND pid <> pg_backend_pid()",
                    )
                    .fetch_one(&su)
                    .await
                    .unwrap();
                    if sisa == 0 {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
                // ... and another worker takes the unit to the end
                let hasil = a
                    .jalankan_unit(provider, tanggal)
                    .await
                    .expect("pekerja kedua menyelesaikan unit");
                assert!(matches!(hasil, HasilUnit::Selesai { .. }), "{hasil:?}");
                catat.store(p.tulis(), Ordering::SeqCst);
            })
        }));
    }
    let galat = b
        .jalankan_unit(u.provider, tanggal)
        .await
        .expect_err("pekerja pertama harus berhenti");
    assert!(
        matches!(&galat, GalatJob::ManifestBerubah(s) if s == "online_dihapus"),
        "{galat}"
    );
    assert_eq!(
        p.tulis(),
        penulisan_setelah_b.load(Ordering::SeqCst),
        "pekerja pertama tidak menulis objek apa pun sesudah unit selesai"
    );
    assert_eq!(
        p.dalam.daftar_kunci().len(),
        objek_sebelum + 1,
        "hanya objek pekerja kedua yang bertambah"
    );
    let (status, jumlah, h02, objek) = u.manifest(u.provider, tanggal).await.unwrap();
    assert_eq!((status.as_str(), jumlah, h02), ("online_dihapus", 5, 1));
    // the manifest names the second worker's object and it is whole
    let kunci =
        KunciObjek::dari_manifest(&u.provider.to_string(), &tanggal.to_string(), &objek).unwrap();
    let rows = BacaArsip::baca_semua(Arc::new(p.clone()), Arc::new(kunci), &*pembungkus(KEK_UJI))
        .await
        .expect("objek di manifest utuh");
    assert_eq!(rows.len(), 5);
    assert_eq!(u.online(u.provider).await.len(), 2);
    u.bersihkan().await;
}

/// B2: even if a stale worker got as far as the database, the manifest of a finished unit does not move (trigger), and
/// the conditional updates of the job change no row.
#[tokio::test]
#[ignore]
async fn manifest_unit_selesai_tidak_bisa_digeser_oleh_job() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    let tanggal = u.tanggal(HARI_LALU).await;
    u.isi(u.provider, HARI_LALU, &bahan()).await;
    job(&u, &p)
        .jalankan_unit(u.provider, tanggal)
        .await
        .expect("selesai");
    for sql in [
        "UPDATE arsip_manifest SET status = 'ditulis', diverifikasi_at = NULL WHERE provider_id = $1",
        "UPDATE arsip_manifest SET status = 'gagal_verifikasi' WHERE provider_id = $1",
        "UPDATE arsip_manifest SET sha256 = repeat('0', 64) WHERE provider_id = $1",
    ] {
        let e = sqlx::query(sql)
            .bind(u.provider)
            .execute(&u.job)
            .await
            .expect_err(sql);
        assert_eq!(
            e.as_database_error().and_then(|d| d.code()).as_deref(),
            Some("23000"),
            "{sql}"
        );
    }
    u.bersihkan().await;
}

/// N3 and the verdict rule: a store that does not answer during the check says nothing about the object, so the unit stays
/// `ditulis` (not `gagal_verifikasi`, which would write a second object), and the next run checks the same object.
#[tokio::test]
#[ignore]
async fn penyimpanan_yang_tidak_menjawab_saat_periksa_tidak_menandai_gagal() {
    use std::sync::atomic::Ordering;
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    let tanggal = u.tanggal(HARI_LALU).await;
    u.isi(u.provider, HARI_LALU, &bahan()).await;

    let mut mati = job(&u, &p);
    mati.henti_setelah = Some(Langkah::ManifestDitulis);
    mati.jalankan_unit(u.provider, tanggal)
        .await
        .expect_err("crash");
    assert_eq!(u.manifest(u.provider, tanggal).await.unwrap().0, "ditulis");

    p.gagal_baca.store(true, Ordering::SeqCst);
    let galat = job(&u, &p)
        .jalankan_unit(u.provider, tanggal)
        .await
        .expect_err("penyimpanan tidak menjawab");
    assert!(
        matches!(&galat, GalatJob::Verifikasi(v) if v.sementara()),
        "{galat}"
    );
    assert_eq!(
        u.manifest(u.provider, tanggal).await.unwrap().0,
        "ditulis",
        "tidak ada putusan tentang objeknya: status tidak berubah"
    );
    assert_eq!(
        u.online(u.provider).await.len(),
        6,
        "tidak ada yang dihapus"
    );

    p.gagal_baca.store(false, Ordering::SeqCst);
    let hasil = job(&u, &p)
        .jalankan_unit(u.provider, tanggal)
        .await
        .expect("pulih");
    assert!(matches!(hasil, HasilUnit::Selesai { .. }), "{hasil:?}");
    assert_eq!(
        p.tulis(),
        1,
        "objek yang sama diperiksa ulang, tidak ditulis lagi"
    );
    u.bersihkan().await;
}

/// N3: an object that the KEK of this process cannot open is never `terverifikasi`. The first worker sealed it under one
/// KEK and crashed; a worker with another KEK checks it from the manifest, finds a cell it cannot open, marks the unit
/// `gagal_verifikasi` and writes a new object that its own KEK opens.
#[tokio::test]
#[ignore]
async fn objek_yang_kek_pekerja_tidak_membukanya_tidak_pernah_terverifikasi() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    let tanggal = u.tanggal(HARI_LALU).await;
    u.isi(u.provider, HARI_LALU, &bahan()).await;
    let mut mati = job(&u, &p);
    mati.henti_setelah = Some(Langkah::ManifestDitulis);
    mati.jalankan_unit(u.provider, tanggal)
        .await
        .expect_err("crash");
    let (_, _, _, objek_lama) = u.manifest(u.provider, tanggal).await.unwrap();

    let lain = JobArsip::baru(
        u.job.clone(),
        Arc::new(p.clone()),
        pembungkus(KEK_LAIN),
        kunci_nik(),
    );
    let hasil = lain
        .jalankan_unit(u.provider, tanggal)
        .await
        .expect("ditulis ulang dengan KEK sendiri");
    assert!(matches!(hasil, HasilUnit::Selesai { .. }), "{hasil:?}");
    assert_eq!(
        p.tulis(),
        2,
        "objek kedua ditulis karena yang pertama tidak terbuka"
    );
    let (_, _, _, objek_baru) = u.manifest(u.provider, tanggal).await.unwrap();
    assert_ne!(
        objek_lama, objek_baru,
        "manifest menunjuk objek yang terbuka"
    );
    let kunci =
        KunciObjek::dari_manifest(&u.provider.to_string(), &tanggal.to_string(), &objek_baru)
            .unwrap();
    BacaArsip::baca_semua(Arc::new(p.clone()), Arc::new(kunci), &*pembungkus(KEK_LAIN))
        .await
        .expect("objek di manifest terbuka dengan KEK yang menulisnya");
    u.bersihkan().await;
}

/// N1: a unit that is `terverifikasi` but whose rows no longer add up (a row arrived between the write and the mark) does
/// not get its rows marked: the mark rolls back, the unit becomes `gagal_verifikasi`, and the next run writes the object
/// again with the row included.
#[tokio::test]
#[ignore]
async fn selisih_jumlah_baris_membatalkan_tanda_dan_menulis_ulang_objeknya() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    let tanggal = u.tanggal(HARI_LALU).await;
    u.isi(u.provider, HARI_LALU, &bahan()).await;
    let mut mati = job(&u, &p);
    mati.henti_setelah = Some(Langkah::ManifestTerverifikasi);
    mati.jalankan_unit(u.provider, tanggal)
        .await
        .expect_err("crash");
    // a completed row arrives for the same day after the object was written
    u.isi(u.provider, HARI_LALU, &[BarisUji::selesai(NIK_B)])
        .await;

    let galat = job(&u, &p)
        .jalankan_unit(u.provider, tanggal)
        .await
        .expect_err("jumlah tidak cocok");
    assert!(matches!(galat, GalatJob::Tidak(_)), "{galat}");
    let ditandai: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM transaction_log WHERE provider_id = $1 AND archived_at IS NOT NULL",
    )
    .bind(u.provider)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(
        ditandai, 0,
        "tanda dibatalkan: tidak ada baris yang bertanda arsip"
    );
    assert_eq!(
        u.manifest(u.provider, tanggal).await.unwrap().0,
        "gagal_verifikasi",
        "unit ditulis ulang di siklus berikutnya"
    );

    let hasil = job(&u, &p)
        .jalankan_unit(u.provider, tanggal)
        .await
        .expect("ditulis ulang");
    assert_eq!(
        hasil,
        HasilUnit::Selesai {
            baris: 6,
            dihapus: 5
        },
        "objek baru memuat baris yang datang belakangan"
    );
    assert_eq!(p.tulis(), 2);
    u.bersihkan().await;
}

/// N1: a date whose unit is already `online_dihapus` is not a candidate even when a late row appears there, and the job can
/// say which units are stuck (the health query).
#[tokio::test]
#[ignore]
async fn tanggal_yang_sudah_selesai_tidak_dipilih_lagi_dan_terlihat_sebagai_unit_macet() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    let tanggal = u.tanggal(HARI_LALU).await;
    u.isi(u.provider, HARI_LALU, &bahan()).await;
    let j = job(&u, &p);
    j.jalankan_unit(u.provider, tanggal).await.expect("selesai");
    assert!(
        j.unit_macet(u.provider).await.unwrap().is_empty(),
        "tidak ada yang macet sebelum baris susulan"
    );

    u.isi(u.provider, HARI_LALU, &[BarisUji::selesai(NIK_B)])
        .await;
    let hasil = j.jalankan_provider(u.provider).await.expect("daftar");
    assert!(
        hasil.is_empty(),
        "tanggal online_dihapus bukan kandidat: {hasil:?}"
    );
    assert_eq!(
        j.unit_macet(u.provider).await.unwrap(),
        vec![(tanggal, "online_dihapus".to_owned())]
    );
    assert_eq!(p.tulis(), 1, "tidak ada objek baru");
    u.bersihkan().await;
}

/// S5: the fingerprint of a NIK key version is registered by the first process that uses it and compared by every later
/// one: the same key passes again, another key for the same version is refused.
#[tokio::test]
#[ignore]
async fn sidik_kunci_nik_dicatat_dan_kunci_lain_untuk_versi_yang_sama_ditolak() {
    let u = Uji::baru().await;
    // version 77 is used by this test only (the table is append-only, so the fingerprint stays in the test database)
    let versi = VersiKunciHmac::baru(77).unwrap();
    let kunci = KunciNikHmac::dari_bytes(versi, &[0x5a; 40]).unwrap();
    pastikan_sidik(&u.job, &kunci)
        .await
        .expect("pendaftaran pertama");
    pastikan_sidik(&u.job, &kunci)
        .await
        .expect("kunci yang sama lolos lagi");
    let lain = KunciNikHmac::dari_bytes(versi, &[0xa5; 40]).unwrap();
    let e = pastikan_sidik(&u.job, &lain)
        .await
        .expect_err("kunci lain untuk versi yang sama");
    assert!(matches!(e, GalatSidik::Beda(77)), "{e}");
    assert!(
        !e.to_string().contains("5a5a") && !e.to_string().contains("a5a5"),
        "pesan tidak memuat bahan kunci"
    );
    u.bersihkan().await;
}

/// A worker that is not the writer of the manifest's current object must not stamp it. The status alone cannot say: after a
/// crash a unit sits at `ditulis` under object K1, and another run may have rewritten the manifest under another object while
/// this worker was checking K1. Marking `terverifikasi` has to match the key and digest of the object this worker checked.
#[tokio::test]
#[ignore]
async fn pekerja_basi_tidak_menandai_terverifikasi_objek_yang_sudah_diganti() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    let tanggal = u.tanggal(HARI_LALU).await;
    u.isi(u.provider, HARI_LALU, &bahan()).await;
    let awal = u.online(u.provider).await;
    let mut mati = job(&u, &p);
    mati.henti_setelah = Some(Langkah::ManifestDitulis);
    mati.jalankan_unit(u.provider, tanggal)
        .await
        .expect_err("crash sesudah manifest ditulis");

    let mut b = job(&u, &p);
    {
        let (su, provider) = (u.su.clone(), u.provider);
        b.sela = Some(Arc::new(move |l| {
            let su = su.clone();
            Box::pin(async move {
                if l != Langkah::ObjekDiperiksa {
                    return;
                }
                // while this worker stands after the check of K1, the manifest names another object (same status)
                sqlx::query(
                    "UPDATE arsip_manifest SET sha256 = repeat('e', 64) WHERE provider_id = $1",
                )
                .bind(provider)
                .execute(&su)
                .await
                .expect("manifest ditulis ulang oleh penulis lain");
            })
        }));
    }
    let galat = b
        .jalankan_unit(u.provider, tanggal)
        .await
        .expect_err("pekerja basi harus berhenti");
    assert!(
        matches!(&galat, GalatJob::ManifestBerubah(s) if s == "ditulis"),
        "{galat}"
    );
    let sha: String =
        sqlx::query_scalar("SELECT sha256::text FROM arsip_manifest WHERE provider_id = $1")
            .bind(u.provider)
            .fetch_one(&u.su)
            .await
            .unwrap();
    assert_eq!(sha, "e".repeat(64), "manifest tidak disentuh pekerja basi");
    assert_eq!(
        u.manifest(u.provider, tanggal).await.unwrap().0,
        "ditulis",
        "tidak ditandai terverifikasi"
    );
    assert_eq!(u.online(u.provider).await, awal, "tidak ada baris dihapus");
    u.bersihkan().await;
}

/// The recovery UPDATE `gagal_verifikasi` -> `ditulis` has the same rule: it replaces the manifest only while the manifest
/// still names the object this run read (key and digest), not merely while the status is the same.
#[tokio::test]
#[ignore]
async fn pemulihan_manifest_gagal_hanya_menimpa_objek_yang_dibaca_run_ini() {
    use std::sync::atomic::Ordering;
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    let tanggal = u.tanggal(HARI_LALU).await;
    u.isi(u.provider, HARI_LALU, &bahan()).await;
    p.tulis_rusak.store(true, Ordering::SeqCst);
    job(&u, &p)
        .jalankan_unit(u.provider, tanggal)
        .await
        .expect_err("objek terpotong");
    p.tulis_rusak.store(false, Ordering::SeqCst);
    assert_eq!(
        u.manifest(u.provider, tanggal).await.unwrap().0,
        "gagal_verifikasi"
    );

    let mut b = job(&u, &p);
    {
        let (su, provider) = (u.su.clone(), u.provider);
        b.sela = Some(Arc::new(move |l| {
            let su = su.clone();
            Box::pin(async move {
                if l != Langkah::ObjekDitulis {
                    return;
                }
                sqlx::query(
                    "UPDATE arsip_manifest SET sha256 = repeat('e', 64) WHERE provider_id = $1",
                )
                .bind(provider)
                .execute(&su)
                .await
                .expect("penulis lain mengganti objek di manifest");
            })
        }));
    }
    let galat = b
        .jalankan_unit(u.provider, tanggal)
        .await
        .expect_err("pemulihan tidak boleh menimpa objek lain");
    assert!(
        matches!(&galat, GalatJob::ManifestBerubah(s) if s == "gagal_verifikasi"),
        "{galat}"
    );
    let sha: String =
        sqlx::query_scalar("SELECT sha256::text FROM arsip_manifest WHERE provider_id = $1")
            .bind(u.provider)
            .fetch_one(&u.su)
            .await
            .unwrap();
    assert_eq!(sha, "e".repeat(64));
    u.bersihkan().await;
}

/// `tandai_baris` stamps `archived_at` only while the manifest is `terverifikasi`, checked inside the same transaction under
/// a row lock: a worker that stands before the stamp while another one marks the object bad must stamp nothing.
#[tokio::test]
#[ignore]
async fn tandai_baris_menolak_manifest_yang_tidak_lagi_terverifikasi() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    let tanggal = u.tanggal(HARI_LALU).await;
    u.isi(u.provider, HARI_LALU, &bahan()).await;
    let awal = u.online(u.provider).await;
    let mut b = job(&u, &p);
    {
        let (su, provider) = (u.su.clone(), u.provider);
        b.sela = Some(Arc::new(move |l| {
            let su = su.clone();
            Box::pin(async move {
                if l != Langkah::ManifestTerverifikasi {
                    return;
                }
                sqlx::query("UPDATE arsip_manifest SET status = 'gagal_verifikasi' WHERE provider_id = $1 AND status = 'terverifikasi'")
                    .bind(provider)
                    .execute(&su)
                    .await
                    .expect("pekerja lain menandai objek rusak");
            })
        }));
    }
    let galat = b
        .jalankan_unit(u.provider, tanggal)
        .await
        .expect_err("tidak boleh menandai baris");
    assert!(
        matches!(&galat, GalatJob::ManifestBerubah(s) if s == "gagal_verifikasi"),
        "{galat}"
    );
    let bertanda: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM transaction_log WHERE provider_id = $1 AND archived_at IS NOT NULL",
    )
    .bind(u.provider)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(bertanda, 0, "tidak ada baris bertanda archived_at");
    assert_eq!(u.online(u.provider).await, awal);
    u.bersihkan().await;
}

/// The fingerprint of the archive KEK is registered by the first process and compared by every later one: the same KEK
/// passes again, another KEK is refused without a word of key material in the message.
#[tokio::test]
#[ignore]
async fn sidik_kek_arsip_dicatat_dan_kek_lain_ditolak() {
    let u = Uji::baru().await;
    pastikan_sidik_kek(&u.job, &*pembungkus(KEK_UJI))
        .await
        .expect("pendaftaran pertama");
    pastikan_sidik_kek(&u.job, &*pembungkus(KEK_UJI))
        .await
        .expect("KEK yang sama lolos lagi");
    let e = pastikan_sidik_kek(&u.job, &*pembungkus(KEK_LAIN))
        .await
        .expect_err("KEK lain");
    assert!(matches!(e, GalatSidikKek::Beda), "{e}");
    let teks = e.to_string();
    assert!(!teks.contains("2222") && !teks.contains("1111"), "{teks}");
}

/// The batch(es) of the item that points at `kode` become `diterima`: the request is no longer held by data balikan.
async fn terima_batch(u: &Uji, kode: Uuid) {
    sqlx::query(
        "UPDATE data_balikan_batch SET status = 'diterima', diterima_at = now()
          WHERE batch_id IN (SELECT batch_id FROM data_balikan_item WHERE kode_transaksi = $1)",
    )
    .bind(kode)
    .execute(&u.su)
    .await
    .expect("batch diterima");
}

/// The second pass (owner decision 2026-11-18): a row that data balikan held at the first pass stays online while its batch is
/// not accepted, goes when the batch is accepted, and only when the object the manifest names is still in the bucket. The
/// manifest of the finished unit is not touched; `arsip_lepas_catatan` says how many went.
#[tokio::test]
#[ignore]
async fn baris_yang_tadinya_ditahan_data_balikan_dilepas_sesudah_batch_diterima() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    let tanggal = u.tanggal(HARI_LALU).await;
    let kode = u
        .isi(
            u.provider,
            HARI_LALU,
            &[
                BarisUji::selesai(NIK_A),
                BarisUji::ditahan(NIK_B),
                BarisUji::ditahan(NIK_C),
            ],
        )
        .await;
    let j = job(&u, &p);
    let hasil = j.jalankan_provider(u.provider).await.expect("daftar unit");
    assert_eq!(
        hasil[0].1.as_ref().expect("unit"),
        &HasilUnit::Selesai {
            baris: 3,
            dihapus: 1
        },
        "first pass: the row nobody holds goes, the two held rows stay"
    );
    let mut ditahan = vec![kode[1], kode[2]];
    ditahan.sort();
    assert_eq!(u.online(u.provider).await, ditahan);

    assert!(
        j.lepas_ditahan_provider(u.provider)
            .await
            .expect("daftar")
            .is_empty(),
        "still held: nothing to release, the unit is not even a candidate"
    );

    terima_batch(&u, kode[1]).await;
    let lepas = j.lepas_ditahan_provider(u.provider).await.expect("daftar");
    assert_eq!(lepas.len(), 1);
    assert_eq!(lepas[0].0, tanggal);
    assert_eq!(*lepas[0].1.as_ref().expect("pelepasan"), 1);
    assert_eq!(
        u.online(u.provider).await,
        vec![kode[2]],
        "the accepted row is gone, the row whose batch is still open stays"
    );
    let (status, jumlah, h02, _) = u.manifest(u.provider, tanggal).await.expect("manifest");
    assert_eq!(
        (status.as_str(), jumlah, h02),
        ("online_dihapus", 3, 2),
        "the finished manifest is frozen: it still says what the first pass left behind"
    );
    let (catatan, dilepas): (i64, i64) = sqlx::query_as(
        "SELECT count(*), coalesce(sum(c.jumlah), 0)::bigint FROM arsip_lepas_catatan c
           JOIN arsip_manifest m ON m.manifest_id = c.manifest_id WHERE m.provider_id = $1",
    )
    .bind(u.provider)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(
        (catatan, dilepas),
        (1, 1),
        "one ledger row, one row released"
    );

    assert!(
        j.lepas_ditahan_provider(u.provider)
            .await
            .expect("daftar")
            .is_empty(),
        "a second run finds nothing left to release (idempotent)"
    );

    // the last held row is accepted, but the bucket no longer has the object: its online copy is the last one
    terima_batch(&u, kode[2]).await;
    let tanpa_objek = job(&u, &Penyimpan::baru());
    let lepas = tanpa_objek
        .lepas_ditahan_provider(u.provider)
        .await
        .expect("daftar");
    assert_eq!(lepas.len(), 1);
    assert!(
        matches!(lepas[0].1, Err(GalatJob::Tidak(_))),
        "{:?}",
        lepas[0].1
    );
    assert_eq!(u.online(u.provider).await, vec![kode[2]]);
    // and the store that has it releases it
    let lepas = j.lepas_ditahan_provider(u.provider).await.expect("daftar");
    assert_eq!(*lepas[0].1.as_ref().expect("pelepasan"), 1);
    assert!(u.online(u.provider).await.is_empty());
    u.bersihkan().await;
}

/// ADR-0006 section 11: `poolrouter_arsip_job_total{hasil}` counts every unit the job ran, from the shared process recorder
/// (the same one `/metrics` serves).
#[tokio::test]
#[ignore]
async fn unit_arsip_dicatat_di_poolrouter_arsip_job_total() {
    let metrik = poolrouter_core::runtime::handle_metrik();
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    u.isi(u.provider, HARI_LALU, &[BarisUji::selesai(NIK_A)])
        .await;
    let tanggal = u.tanggal(HARI_LALU).await;
    let hari_ini = u.tanggal(0).await;
    let nama = "poolrouter_arsip_job_total";
    let sebelum = metrik.render();
    let (selesai0, dilewati0) = (
        hitung_metrik(&sebelum, nama, "selesai"),
        hitung_metrik(&sebelum, nama, "dilewati"),
    );
    let j = job(&u, &p);
    assert!(matches!(
        j.jalankan_unit(u.provider, tanggal).await,
        Ok(HasilUnit::Selesai { .. })
    ));
    assert!(matches!(
        j.jalankan_unit(u.provider, hari_ini).await,
        Ok(HasilUnit::Dilewati(AlasanLewat::DalamJendela))
    ));
    let sesudah = metrik.render();
    assert_eq!(hitung_metrik(&sesudah, nama, "selesai"), selesai0 + 1);
    assert_eq!(hitung_metrik(&sesudah, nama, "dilewati"), dilewati0 + 1);
    // no label carries an id or a value from a row
    for l in sesudah.lines().filter(|l| l.starts_with(nama)) {
        assert!(
            l.contains(r#"{hasil=""#) && !l.contains(&u.provider.to_string()),
            "{l}"
        );
    }
    u.bersihkan().await;
}
