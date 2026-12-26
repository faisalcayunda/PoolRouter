//! Adapter S3 arsip terhadap penyimpanan objek S3-compatible sungguhan (BE-4): satu putaran tulis, periksa, baca
//! terarah, dan penolakan menimpa kunci yang sama (`If-None-Match: *`) lewat `S3::dari_pengaturan`, tanpa PostgreSQL.
//!
//! Berjalan hanya bila `POOLROUTER_TEST_S3_ENDPOINT` diisi; tanpa itu uji ini **dilewati dengan pesan** (bukan gagal),
//! karena gate backend tidak menyalakan penyimpanan objek. Jalankan terhadap dev lane:
//!
//! ```text
//! POOLROUTER_TEST_S3_ENDPOINT=http://127.0.0.1:9000 POOLROUTER_TEST_S3_BUCKET=poolrouter-arsip-dev \
//! POOLROUTER_TEST_S3_ACCESS_KEY=... POOLROUTER_TEST_S3_SECRET_KEY=... cargo test -p poolrouter-worker --test arsip_s3
//! ```
//!
//! Dengan `POOLROUTER_TEST_S3_RESTORE_ACCESS_KEY` dan `POOLROUTER_TEST_S3_RESTORE_SECRET_KEY` (kredensial jalur restore, hanya
//! baca) uji ini juga membuktikan pemisahan kredensial di bucket: kunci itu boleh `get` dan `head` objek yang ditulis kunci
//! arsip, tetapi `put` ditolak bucket. Tanpa keduanya bagian itu dilewati dengan pesan.
//!
//! Penyiapannya (profil compose `objstore`) ada di `docs/runbook/arsip-branch-shaal.md`. NIK sintetis saja.

use std::sync::Arc;

use chrono::Utc;
use poolrouter_core::admin::Nik;
use poolrouter_core::arsip::{
    BacaArsip, BarisArsip, GalatArsip, KunciObjek, ParameterTulis, PembacaArsip, PembungkusDek,
    PembungkusKekAwal, PenyimpanArsip, S3, SaringanNik, TulisArsip, Verifikasi, VersiKunciHmac,
};
use poolrouter_core::nik_hmac::{KunciNikHmac, nik_hmac};
use uuid::Uuid;

fn pengaturan() -> Option<(String, String, String, String)> {
    let e = std::env::var("POOLROUTER_TEST_S3_ENDPOINT").ok()?;
    Some((
        e,
        std::env::var("POOLROUTER_TEST_S3_BUCKET").expect("POOLROUTER_TEST_S3_BUCKET"),
        std::env::var("POOLROUTER_TEST_S3_ACCESS_KEY").expect("POOLROUTER_TEST_S3_ACCESS_KEY"),
        std::env::var("POOLROUTER_TEST_S3_SECRET_KEY").expect("POOLROUTER_TEST_S3_SECRET_KEY"),
    ))
}

#[tokio::test]
async fn putaran_tulis_periksa_dan_baca_terarah_lewat_s3() {
    let Some((endpoint, bucket, akses, rahasia)) = pengaturan() else {
        eprintln!(
            "DILEWATI: POOLROUTER_TEST_S3_ENDPOINT tidak diisi, adapter S3 tidak diuji terhadap penyimpanan objek"
        );
        return;
    };
    let s3 = S3::dari_pengaturan(
        &bucket,
        Some(&endpoint),
        "us-east-1",
        endpoint.starts_with("http://"),
        &akses,
        &rahasia,
        "uji",
    )
    .expect("S3 siap");
    let pembungkus = PembungkusKekAwal::dari_isi_kek(&"33".repeat(32)).unwrap();
    let kunci_nik =
        KunciNikHmac::dari_secret("kunci-hmac-nik-uji-sintetis-dengan-panjang-cukup").unwrap();
    let nik = |n: &str| Nik::parse(n).unwrap();
    let baris = |kode: Uuid, n: &str| {
        BarisArsip::baru(
            kode.to_string(),
            nik_hmac(&kunci_nik, VersiKunciHmac::F1, &nik(n)).unwrap(),
            nik(n),
            format!(r#"{{"kode_transaksi":"{kode}"}}"#),
            Utc::now(),
        )
    };
    let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
    // a key no other run uses, so a leftover object cannot make the test pass
    let kunci = KunciObjek::unit_transaction_log(
        &Uuid::now_v7().to_string(),
        "2026-01-01",
        &Uuid::now_v7().simple().to_string(),
    )
    .unwrap();

    let ringkasan = TulisArsip::tulis_ke(
        &s3,
        &kunci,
        vec![baris(a, "0000000000000301"), baris(b, "0000000000000302")],
        &ParameterTulis::transaction_log(),
        &pembungkus,
    )
    .await
    .expect("tulis");
    assert_eq!(ringkasan.jumlah_baris, 2);
    assert_eq!(s3.head(&kunci).await.unwrap(), Some(ringkasan.ukuran));
    Verifikasi::verifikasi(&s3, &ringkasan)
        .await
        .expect("DQ-15 lulus terhadap objek di S3");

    // a targeted read: one NIK, through range GETs
    let dek: Arc<dyn PenyimpanArsip> = Arc::new(s3);
    let h = nik_hmac(&kunci_nik, VersiKunciHmac::F1, &nik("0000000000000302")).unwrap();
    let (rows, _dibaca) = BacaArsip::cari(
        dek.clone(),
        Arc::new(kunci.clone()),
        &SaringanNik::baru([h.as_str()]),
        &pembungkus as &dyn PembungkusDek,
    )
    .await
    .expect("cari");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].kode_transaksi, b.to_string());

    // the same key again is refused and the first object stays (AC-19, B2): the port never overwrites, which only holds on
    // the store if it honours `If-None-Match: *`. This is the check that shows whether the dev bucket does.
    let lagi = TulisArsip::tulis_ke(
        &*dek,
        &kunci,
        vec![baris(a, "0000000000000301")],
        &ParameterTulis::transaction_log(),
        &pembungkus,
    )
    .await
    .expect_err("kunci yang sama tidak boleh ditimpa");
    assert_eq!(lagi, GalatArsip::ObjekSudahAda);
    assert_eq!(dek.head(&kunci).await.unwrap(), Some(ringkasan.ukuran));
    Verifikasi::verifikasi(&*dek, &ringkasan)
        .await
        .expect("objek pertama utuh sesudah put yang ditolak");

    // the restore lane's own credential reads what the archive lane wrote, and the bucket refuses its writes
    if let (Ok(akses_r), Ok(rahasia_r)) = (
        std::env::var("POOLROUTER_TEST_S3_RESTORE_ACCESS_KEY"),
        std::env::var("POOLROUTER_TEST_S3_RESTORE_SECRET_KEY"),
    ) {
        let baca = S3::dari_pengaturan(
            &bucket,
            Some(&endpoint),
            "us-east-1",
            endpoint.starts_with("http://"),
            &akses_r,
            &rahasia_r,
            "uji-restore",
        )
        .expect("S3 restore siap");
        assert_eq!(baca.head(&kunci).await.unwrap(), Some(ringkasan.ukuran));
        Verifikasi::verifikasi(&baca, &ringkasan)
            .await
            .expect("kredensial restore membaca objek yang utuh");
        let (rows, _) = BacaArsip::cari(
            Arc::new(baca),
            Arc::new(kunci.clone()),
            &SaringanNik::baru([h.as_str()]),
            &pembungkus as &dyn PembungkusDek,
        )
        .await
        .expect("cari dengan kredensial restore");
        assert_eq!(rows.len(), 1);
        // the same credential cannot write, not even a new key: the bucket, not this process, says no
        let baca = S3::dari_pengaturan(
            &bucket,
            Some(&endpoint),
            "us-east-1",
            endpoint.starts_with("http://"),
            &akses_r,
            &rahasia_r,
            "uji-restore",
        )
        .expect("S3 restore siap");
        let tulis = KunciObjek::unit_transaction_log(
            "provider-uji-restore",
            "2026-01-01",
            &Uuid::now_v7().simple().to_string(),
        )
        .unwrap();
        let e = baca
            .put(&tulis, b"tidak-boleh".to_vec())
            .await
            .expect_err("kredensial restore tidak boleh put");
        assert!(
            matches!(e, GalatArsip::Penyimpanan(_)),
            "bukan galat penyimpanan: {e:?}"
        );
        assert_eq!(
            dek.head(&tulis).await.unwrap(),
            None,
            "tidak ada objek tertulis"
        );
    } else {
        eprintln!(
            "DILEWATI: POOLROUTER_TEST_S3_RESTORE_ACCESS_KEY/SECRET_KEY tidak diisi, pemisahan kredensial bucket tidak diuji"
        );
    }

    // a retry under a new attempt id lands next to it
    let kunci_lain = KunciObjek::unit_transaction_log(
        "provider-uji",
        "2026-01-01",
        &Uuid::now_v7().simple().to_string(),
    )
    .unwrap();
    dek.put(&kunci_lain, b"percobaan".to_vec())
        .await
        .expect("kunci baru boleh ditulis");
    assert_eq!(dek.head(&kunci_lain).await.unwrap(), Some(9));
}
