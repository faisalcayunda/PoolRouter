//! Restore arsip terhadap PostgreSQL sungguhan (BE-4, ADR-0006 bagian 8, "Pencarian arsip" opsi A).
//!
//! Arsip dibuat oleh job arsip yang sama dengan produksi (pool `pr_job_arsip`), lalu permintaan restore ditulis
//! seperti admin API menulisnya (baris permintaan dan baris audit `minta_restore` dalam satu transaksi) dan
//! dikerjakan worker restore di pool `pr_restore`. NIK sintetis saja; permintaan hanya memuat HMAC-nya.

mod arsip_bahan;

use std::sync::Arc;

use poolrouter_core::admin::Nik;
use poolrouter_core::arsip::VersiKunciHmac;
use poolrouter_core::nik_hmac::nik_hmac;
use poolrouter_worker::arsip::JobArsip;
use poolrouter_worker::restore::JobRestore;
use serde_json::{Value, json};
use sqlx::Row;
use uuid::Uuid;

use arsip_bahan::{
    BarisUji, KEK_LAIN, KEK_UJI, NIK_A, NIK_B, NIK_C, NIK_TIDAK_ADA, Penyimpan, Uji, hitung_metrik,
    kunci_nik, pembungkus,
};

const AUDITOR: &str = "00000000-0000-7000-8000-000000000003";

fn hmac_nik(nik: &str) -> String {
    nik_hmac(&kunci_nik(), VersiKunciHmac::F1, &Nik::parse(nik).unwrap())
        .unwrap()
        .as_str()
        .to_owned()
}

/// Arsipkan dua hari (120 dan 119 hari lalu) dengan isi berbeda; mengembalikan kode_transaksi tiap hari.
async fn arsipkan_dua_hari(u: &Uji, p: &Penyimpan) -> (Vec<Uuid>, Vec<Uuid>) {
    let h1 = u
        .isi(
            u.provider,
            120,
            &[
                BarisUji::selesai(NIK_A),
                BarisUji::selesai(NIK_B),
                BarisUji::tanpa_nik(),
            ],
        )
        .await;
    let h2 = u
        .isi(
            u.provider,
            119,
            &[BarisUji::selesai(NIK_A), BarisUji::selesai(NIK_C)],
        )
        .await;
    let job = JobArsip::baru(
        u.job.clone(),
        Arc::new(p.clone()),
        pembungkus(KEK_UJI),
        kunci_nik(),
    );
    let hasil = job.jalankan_provider(u.provider).await.expect("arsip");
    assert_eq!(hasil.len(), 2);
    for (_, h) in hasil {
        h.expect("unit selesai");
    }
    assert!(
        u.online(u.provider).await.is_empty(),
        "semuanya sudah dipindah ke arsip"
    );
    (h1, h2)
}

/// Tulis permintaan restore seperti admin API: baris permintaan dan audit `minta_restore` dalam satu transaksi.
async fn minta(u: &Uji, hari_mulai: i32, hari_selesai: i32, nik: Option<&str>) -> Uuid {
    let restore_id = Uuid::now_v7();
    let audit_id = Uuid::now_v7();
    let auditor = Uuid::parse_str(AUDITOR).unwrap();
    let mulai = u.tanggal(hari_mulai).await;
    let selesai = u.tanggal(hari_selesai).await;
    let filter: Option<Value> = nik.map(|n| json!([{"versi": 1, "hmac": hmac_nik(n)}]));
    let mut tx = u.su.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, hasil, sumber_ip, sesi_id, alasan, target_restore_id, sumber, filter_kueri)
         VALUES ($1, $2, 'auditor', 'minta_restore', 'tidak_ada', 'diizinkan', '10.0.0.9', 'sesi-uji', 'pemeriksaan rutin uji restore', $3, 'online', '{}')",
    )
    .bind(audit_id)
    .bind(auditor)
    .bind(restore_id)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO arsip_restore_permintaan (restore_id, diminta_oleh, audit_id, provider_id, rentang_mulai, rentang_selesai, nik_hmac_per_versi, nik_tersamar, alasan, status)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'pemeriksaan rutin uji restore', 'antre')",
    )
    .bind(restore_id)
    .bind(auditor)
    .bind(audit_id)
    .bind(u.provider)
    .bind(mulai)
    .bind(selesai)
    .bind(filter)
    .bind(nik.map(|n| n[12..].to_owned()))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    restore_id
}

async fn status(u: &Uji, id: Uuid) -> (String, Option<i64>, Option<String>) {
    let r = sqlx::query("SELECT status, jumlah_baris_pulih, error_terakhir FROM arsip_restore_permintaan WHERE restore_id = $1")
        .bind(id)
        .fetch_one(&u.su)
        .await
        .unwrap();
    (
        r.get("status"),
        r.get("jumlah_baris_pulih"),
        r.get("error_terakhir"),
    )
}

async fn pulih(u: &Uji, id: Uuid) -> Vec<Uuid> {
    sqlx::query_scalar("SELECT kode_transaksi FROM arsip_pulih.transaction_log WHERE restore_id = $1 ORDER BY kode_transaksi")
        .bind(id)
        .fetch_all(&u.su)
        .await
        .unwrap()
}

fn restore(u: &Uji, p: &Penyimpan, kek: &str) -> JobRestore {
    JobRestore::baru(u.restore.clone(), Arc::new(p.clone()), pembungkus(kek))
}

#[tokio::test]
#[ignore]
async fn restore_terarah_menemukan_nik_yang_ada_dan_tidak_menemukan_yang_tidak_ada() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    let (h1, h2) = arsipkan_dua_hari(&u, &p).await;
    let ada = minta(&u, 121, 118, Some(NIK_A)).await;
    let tak_ada = minta(&u, 121, 118, Some(NIK_TIDAK_ADA)).await;
    let ringkas = restore(&u, &p, KEK_UJI)
        .jalankan_siklus()
        .await
        .expect("siklus");
    // the table is shared with other suites (the admin API tests leave `antre` requests): assert on our own two
    assert!(
        ringkas.siap.contains(&ada) && ringkas.siap.contains(&tak_ada),
        "{ringkas:?}"
    );

    let (st, n, galat) = status(&u, ada).await;
    assert_eq!(
        (st.as_str(), n, galat),
        ("siap", Some(2), None),
        "NIK A ada di dua hari"
    );
    let mut diharapkan = vec![h1[0], h2[0]];
    diharapkan.sort();
    assert_eq!(
        pulih(&u, ada).await,
        diharapkan,
        "hanya baris NIK A yang dipulihkan"
    );
    let (st, n, _) = status(&u, tak_ada).await;
    assert_eq!(
        (st.as_str(), n),
        ("siap", Some(0)),
        "NIK yang tidak ada: siap dengan nol baris"
    );
    assert!(pulih(&u, tak_ada).await.is_empty());

    // the validity is 14 days from the moment it became ready
    let hari: f64 = sqlx::query_scalar("SELECT (extract(epoch FROM kedaluwarsa_at - siap_at) / 86400)::float8 FROM arsip_restore_permintaan WHERE restore_id = $1")
        .bind(ada)
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert!((hari - 14.0).abs() < 0.001, "masa berlaku {hari} hari");

    // one restore_arsip audit row per request, with the reason and no NIK
    let audit: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_akses WHERE aksi = 'restore_arsip' AND target_restore_id = $1 AND sumber = 'arsip' AND length(alasan) >= 10")
        .bind(ada)
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert_eq!(audit, 1);
    u.bersihkan().await;
}

#[tokio::test]
#[ignore]
async fn restore_tanpa_nik_memulihkan_seluruh_baris_rentang_dan_isinya_sama_dengan_aslinya() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    let kode = u
        .isi(
            u.provider,
            120,
            &[BarisUji::selesai(NIK_A), BarisUji::tanpa_nik()],
        )
        .await;
    // the original rows as JSON before they leave the online table (nik included: restored rows carry it)
    let asli: Vec<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(l) FROM transaction_log l WHERE provider_id = $1 ORDER BY kode_transaksi",
    )
    .bind(u.provider)
    .fetch_all(&u.su)
    .await
    .unwrap();
    let job = JobArsip::baru(
        u.job.clone(),
        Arc::new(p.clone()),
        pembungkus(KEK_UJI),
        kunci_nik(),
    );
    job.jalankan_unit(u.provider, u.tanggal(120).await)
        .await
        .expect("arsip");

    let id = minta(&u, 120, 120, None).await;
    restore(&u, &p, KEK_UJI)
        .jalankan_siklus()
        .await
        .expect("siklus");
    assert_eq!(status(&u, id).await.0, "siap");
    let pulih_json: Vec<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(a) - 'restore_id' - 'archived_at' FROM arsip_pulih.transaction_log a WHERE restore_id = $1 ORDER BY kode_transaksi",
    )
    .bind(id)
    .fetch_all(&u.su)
    .await
    .unwrap();
    let asli: Vec<Value> = asli
        .into_iter()
        .map(|mut v| {
            let o = v.as_object_mut().unwrap();
            o.remove("archived_at");
            v
        })
        .collect();
    assert_eq!(
        pulih_json, asli,
        "baris pulihan sama dengan aslinya, kolom demi kolom"
    );
    assert_eq!(pulih(&u, id).await.len(), kode.len());
    u.bersihkan().await;
}

#[tokio::test]
#[ignore]
async fn tidak_ada_nik_utuh_di_tabel_permintaan_maupun_audit_restore() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    arsipkan_dua_hari(&u, &p).await;
    let id = minta(&u, 121, 118, Some(NIK_A)).await;
    restore(&u, &p, KEK_UJI).jalankan_siklus().await.unwrap();
    for nik in [NIK_A, NIK_B, NIK_C] {
        let n: i64 = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM arsip_restore_permintaan r WHERE r::text LIKE '%' || $1 || '%')
                  + (SELECT count(*) FROM audit_akses a WHERE a::text LIKE '%' || $1 || '%')",
        )
        .bind(nik)
        .fetch_one(&u.su)
        .await
        .unwrap();
        assert_eq!(
            n, 0,
            "NIK utuh {nik} tidak boleh ada di permintaan atau audit"
        );
    }
    assert_eq!(status(&u, id).await.0, "siap");
    u.bersihkan().await;
}

#[tokio::test]
#[ignore]
async fn hasil_restore_kedaluwarsa_dan_barisnya_hilang_bersama_pseudonim() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    arsipkan_dua_hari(&u, &p).await;
    let id = minta(&u, 121, 118, Some(NIK_A)).await;
    let r = restore(&u, &p, KEK_UJI);
    r.jalankan_siklus().await.unwrap();
    assert_eq!(pulih(&u, id).await.len(), 2);

    // not yet due
    assert_eq!(r.kedaluwarsakan().await.unwrap(), 0);
    assert_eq!(pulih(&u, id).await.len(), 2);

    // 14 days later
    sqlx::query("UPDATE arsip_restore_permintaan SET kedaluwarsa_at = now() - interval '1 minute', siap_at = now() - interval '14 days', mulai_at = now() - interval '14 days' WHERE restore_id = $1")
        .bind(id)
        .execute(&u.su)
        .await
        .unwrap();
    assert_eq!(r.kedaluwarsakan().await.unwrap(), 1);
    assert!(
        pulih(&u, id).await.is_empty(),
        "AR-07: baris pulihan dihapus"
    );
    let (st, ..) = status(&u, id).await;
    assert_eq!(st, "kedaluwarsa");
    let kosong: bool = sqlx::query_scalar("SELECT nik_hmac_per_versi IS NULL AND nik_tersamar IS NULL FROM arsip_restore_permintaan WHERE restore_id = $1")
        .bind(id)
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert!(kosong, "pseudonim dikosongkan");
    u.bersihkan().await;
}

#[tokio::test]
#[ignore]
async fn permintaan_yang_ditinggalkan_crash_diambil_lagi_dan_hasilnya_tidak_ganda() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    arsipkan_dua_hari(&u, &p).await;
    let id = minta(&u, 121, 118, Some(NIK_A)).await;
    let r = restore(&u, &p, KEK_UJI);

    // a worker copied the rows, then died before it could mark the request ready: simulate it by running the
    // restore once and putting the request back to berjalan, an hour and a half old
    r.jalankan_siklus().await.unwrap();
    assert_eq!(pulih(&u, id).await.len(), 2);
    sqlx::query("UPDATE arsip_restore_permintaan SET status = 'berjalan', mulai_at = now() - interval '90 minutes', siap_at = NULL, kedaluwarsa_at = NULL WHERE restore_id = $1")
        .bind(id)
        .execute(&u.su)
        .await
        .unwrap();
    // a request that is berjalan for less than the limit is left alone
    let segar = minta(&u, 121, 118, Some(NIK_A)).await;
    sqlx::query("UPDATE arsip_restore_permintaan SET status = 'berjalan', mulai_at = now() - interval '5 minutes' WHERE restore_id = $1")
        .bind(segar)
        .execute(&u.su)
        .await
        .unwrap();

    r.jalankan_siklus().await.unwrap();
    assert_eq!(status(&u, id).await.0, "siap");
    assert_eq!(pulih(&u, id).await.len(), 2);
    assert_eq!(
        status(&u, segar).await.0,
        "berjalan",
        "yang baru berjalan 5 menit bukan yatim"
    );
    // a second pass changes nothing and duplicates nothing
    r.jalankan_siklus().await.unwrap();
    assert_eq!(pulih(&u, id).await.len(), 2);
    u.bersihkan().await;
}

#[tokio::test]
#[ignore]
async fn kegagalan_dicatat_dengan_kode_pendek_tanpa_isi_baris() {
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    arsipkan_dua_hari(&u, &p).await;

    // KEK that does not open the objects
    let id = minta(&u, 121, 118, Some(NIK_A)).await;
    restore(&u, &p, KEK_LAIN).jalankan_siklus().await.unwrap();
    let (st, n, galat) = status(&u, id).await;
    assert_eq!((st.as_str(), n), ("gagal", None));
    assert_eq!(galat.as_deref(), Some("kek_tidak_membuka"));

    // storage that cannot be read
    let id2 = minta(&u, 121, 118, None).await;
    p.gagal_baca
        .store(true, std::sync::atomic::Ordering::SeqCst);
    restore(&u, &p, KEK_UJI).jalankan_siklus().await.unwrap();
    let (st, _, galat) = status(&u, id2).await;
    assert_eq!(st, "gagal");
    assert_eq!(
        galat.as_deref(),
        Some("penyimpanan_gagal"),
        "a store that does not answer is the store's failure, not a verdict on the object"
    );
    let g = galat.unwrap_or_default();
    assert!(
        !g.chars().any(|c| c.is_ascii_digit()),
        "kode galat tidak memuat angka dari isi baris: {g}"
    );
    p.gagal_baca
        .store(false, std::sync::atomic::Ordering::SeqCst);
    u.bersihkan().await;
}

/// N3: restore reads the object the manifest names and refuses one that is not the object it describes. Without a NIK the whole
/// object is read anyway, so the digest is checked; with a NIK only the size is (footer and matching row groups are all
/// that is read), and every cell it opens is authenticated.
#[tokio::test]
#[ignore]
async fn objek_yang_tidak_sama_dengan_manifest_ditolak_dengan_kode_tetap() {
    use poolrouter_core::arsip::KunciObjek;
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    arsipkan_dua_hari(&u, &p).await;
    let tanggal = u.tanggal(120).await;
    let (_, _, _, objek) = u.manifest(u.provider, tanggal).await.expect("manifest");
    let kunci =
        KunciObjek::dari_manifest(&u.provider.to_string(), &tanggal.to_string(), &objek).unwrap();
    let asli = p.dalam.bytes_mentah(&kunci).unwrap();

    // one flipped byte, same size: only the digest sees it (restore without a NIK reads the whole object)
    let mut rusak = asli.clone();
    let tengah = rusak.len() / 2;
    rusak[tengah] ^= 0xFF;
    p.dalam.timpa_untuk_uji(&kunci, rusak);
    let id = minta(&u, 120, 120, None).await;
    restore(&u, &p, KEK_UJI).jalankan_siklus().await.unwrap();
    let (st, _, galat) = status(&u, id).await;
    assert_eq!(st, "gagal");
    assert_eq!(galat.as_deref(), Some("objek_tidak_cocok_manifest"));
    assert!(
        pulih(&u, id).await.is_empty(),
        "tidak ada baris dari objek yang salah"
    );

    // a truncated object: the size differs, which the targeted path checks too
    p.dalam
        .timpa_untuk_uji(&kunci, asli[..asli.len() - 8].to_vec());
    let id2 = minta(&u, 120, 120, Some(NIK_A)).await;
    restore(&u, &p, KEK_UJI).jalankan_siklus().await.unwrap();
    let (st, _, galat) = status(&u, id2).await;
    assert_eq!(st, "gagal");
    assert_eq!(galat.as_deref(), Some("objek_tidak_cocok_manifest"));

    // the real object back: restore works again
    p.dalam.timpa_untuk_uji(&kunci, asli);
    let id3 = minta(&u, 120, 120, Some(NIK_A)).await;
    restore(&u, &p, KEK_UJI).jalankan_siklus().await.unwrap();
    assert_eq!(status(&u, id3).await.0, "siap");
    u.bersihkan().await;
}

/// ADR-0006 section 11: `poolrouter_restore_total{hasil}` counts a request that became `siap` and one that became `gagal`.
#[tokio::test]
#[ignore]
async fn siklus_restore_dicatat_di_poolrouter_restore_total() {
    let metrik = poolrouter_core::runtime::handle_metrik();
    let u = Uji::baru().await;
    let p = Penyimpan::baru();
    arsipkan_dua_hari(&u, &p).await;
    let nama = "poolrouter_restore_total";
    let sebelum = metrik.render();
    let (siap0, gagal0) = (
        hitung_metrik(&sebelum, nama, "siap"),
        hitung_metrik(&sebelum, nama, "gagal"),
    );

    let baik = minta(&u, 121, 118, Some(NIK_A)).await;
    restore(&u, &p, KEK_UJI).jalankan_siklus().await.unwrap();
    assert_eq!(status(&u, baik).await.0, "siap");
    let buruk = minta(&u, 121, 118, None).await;
    restore(&u, &p, KEK_LAIN).jalankan_siklus().await.unwrap();
    assert_eq!(status(&u, buruk).await.0, "gagal");

    let sesudah = metrik.render();
    assert_eq!(hitung_metrik(&sesudah, nama, "siap"), siap0 + 1);
    assert_eq!(hitung_metrik(&sesudah, nama, "gagal"), gagal0 + 1);
    u.bersihkan().await;
}
