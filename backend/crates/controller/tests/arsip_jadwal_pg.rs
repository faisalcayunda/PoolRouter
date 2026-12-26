//! Seam test: penjadwal arsip (BE-4) dengan database nyata, sebagai `pr_controller`.
//!
//! Fixture: provider dengan baris selesai di luar jendela online yang belum diarsipkan (terbit), provider yang hanya
//! punya baris di dalam jendela (tidak terbit), provider yang unitnya sudah selesai diarsipkan (tidak terbit), provider
//! dengan manifest setengah jalan setelah crash (terbit), dan provider yang hanya punya percobaan yang belum selesai
//! (tidak terbit). Pesan membawa `provider_id` ke `pr.jobs.arsip` dan tidak membawa apa pun yang lain.
//!
//! Run by `make -C backend uji-pg`; `#[ignore]` because the test needs `POOLROUTER_TEST_DATABASE_URL_CONTROLLER` and
//! `POOLROUTER_TEST_DATABASE_URL_SU`. Data sintetis saja (NIK berawalan `00`).

use std::sync::{Arc, Mutex as StdMutex};

use poolrouter_controller::arsip_jadwal::{
    ArsipJadwal, RestoreKedaluwarsa, jalankan_siklus_arsip, jatuh_tempo, kedaluwarsakan_restore,
    provider_jatuh_tempo, provider_lepas_kandidat,
};
use poolrouter_controller::jadwal::Pekerjaan;
use poolrouter_core::queue::{ANTREAN_ARSIP, JobPublisher, QueueError};
use sqlx::PgPool;
use uuid::Uuid;

fn env(nama: &str) -> String {
    std::env::var(nama)
        .unwrap_or_else(|_| panic!("{nama} belum diset; jalankan lewat `make -C backend uji-pg`"))
}

async fn pool(var: &str) -> PgPool {
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(4)
        .connect(&env(var))
        .await
        .expect("koneksi PostgreSQL uji")
}

struct PublisherTiruan(Arc<StdMutex<Vec<(String, Uuid)>>>);

impl JobPublisher for PublisherTiruan {
    async fn publish(&self, queue: &str, request_id: Uuid) -> Result<(), QueueError> {
        self.0.lock().unwrap().push((queue.to_owned(), request_id));
        Ok(())
    }
}

struct Bahan {
    su: PgPool,
    lama: Uuid,
    baru: Uuid,
    selesai: Uuid,
    setengah: Uuid,
    tertunda: Uuid,
    /// Unit `online_dihapus` yang kemudian kedatangan baris baru yang belum bertanda (N1): tidak boleh terbit.
    macet: Uuid,
}

impl Bahan {
    fn semua(&self) -> [Uuid; 6] {
        [
            self.lama,
            self.baru,
            self.selesai,
            self.setengah,
            self.tertunda,
            self.macet,
        ]
    }

    async fn buat() -> Self {
        let su = pool("POOLROUTER_TEST_DATABASE_URL_SU").await;
        let b = Self {
            su,
            lama: Uuid::now_v7(),
            baru: Uuid::now_v7(),
            selesai: Uuid::now_v7(),
            setengah: Uuid::now_v7(),
            tertunda: Uuid::now_v7(),
            macet: Uuid::now_v7(),
        };
        let mut tx = b.su.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        for id in b.semua() {
            sqlx::query("INSERT INTO provider (provider_id, nama, data_balikan_aktif) VALUES ($1, $2, false)")
                .bind(id)
                .bind(format!("uji-arsip-jadwal-{id}"))
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        // (provider, hari lalu, status_akses, archived_at?)
        let log = [
            (b.lama, 130, Some("berhasil"), false),
            (b.baru, 10, Some("berhasil"), false),
            (b.selesai, 130, Some("berhasil"), true),
            (b.setengah, 130, Some("berhasil"), true),
            (b.tertunda, 130, None, false),
            (b.macet, 130, Some("berhasil"), false),
        ];
        for (pid, hari, status, diarsip) in log {
            sqlx::query(
                "INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id,
                    downstream_endpoint_id, provider_config_version, endpoint_config_version, nik, requested_at, status_akses,
                    log_mode, worker_id, archived_at)
                 VALUES ($1, $2, 1, $3, $4, $5, $6, 1, 1, '0000000000000201',
                    (((now() AT TIME ZONE 'Asia/Jakarta')::date - $7::int)::timestamp + interval '10 hours') AT TIME ZONE 'Asia/Jakarta',
                    $8, 'metadata_only', 'w-uji', CASE WHEN $9 THEN now() ELSE NULL END)",
            )
            .bind(Uuid::now_v7())
            .bind(Uuid::now_v7())
            .bind(pid)
            .bind(Uuid::now_v7())
            .bind(Uuid::now_v7())
            .bind(Uuid::now_v7())
            .bind(hari)
            .bind(status)
            .bind(diarsip)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        // `selesai`: the manifest says online_dihapus (rows that stay online are held by data balikan and are marked archived).
        // `setengah`: the object was verified, the delete never ran.
        for (pid, status) in [
            (b.selesai, "online_dihapus"),
            (b.setengah, "terverifikasi"),
            (b.macet, "online_dihapus"),
        ] {
            sqlx::query(
                "INSERT INTO arsip_manifest (manifest_id, tabel_sumber, provider_id, tanggal_wib, objek_kunci, format, versi_contract, jumlah_baris,
                    kode_transaksi_min, kode_transaksi_maks, sha256, ukuran_byte, kunci_hmac_versi, nik_mode, payload_mode, status, diverifikasi_at, online_dihapus_at)
                 VALUES ($1, 'transaction_log', $2, (now() AT TIME ZONE 'Asia/Jakarta')::date - 130, $3, 'parquet-zstd-1', '0.9.5', 1,
                    $4, $4, repeat('a', 64), 10, 1, 'plaintext', 'plaintext', $5, now(), CASE WHEN $5 = 'online_dihapus' THEN now() END)",
            )
            .bind(Uuid::now_v7())
            .bind(pid)
            .bind(format!("arsip/uji/{pid}.parquet"))
            .bind(Uuid::now_v7())
            .bind(status)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        tx.commit().await.unwrap();
        b
    }

    async fn bersihkan(&self) {
        let mut tx = self.su.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        for sql in [
            "DELETE FROM arsip_manifest WHERE provider_id = ANY($1)",
            "DELETE FROM transaction_log WHERE provider_id = ANY($1)",
            "DELETE FROM provider WHERE provider_id = ANY($1)",
        ] {
            sqlx::query(sql)
                .bind(self.semua().to_vec())
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
    }
}

#[tokio::test]
#[ignore]
async fn menerbitkan_provider_yang_punya_satuan_jatuh_tempo_dan_hanya_itu() {
    let b = Bahan::buat().await;
    let db = pool("POOLROUTER_TEST_DATABASE_URL_CONTROLLER").await;

    let provider_tempo = provider_jatuh_tempo(&db).await.expect("kueri");
    let mine: Vec<Uuid> = provider_tempo
        .iter()
        .copied()
        .filter(|id| b.semua().contains(id))
        .collect();
    let mut diharapkan = vec![b.lama, b.setengah];
    diharapkan.sort();
    assert_eq!(
        mine, diharapkan,
        "terbit: baris lama yang belum diarsipkan dan unit yang setengah jalan"
    );

    // the oldest unfinished unit of each: both are 130 days old, the window is 90 days, so 40 days late
    let tempo = jatuh_tempo(&db).await.expect("kueri");
    for id in [b.lama, b.setengah] {
        let j = tempo.iter().find(|j| j.provider_id == id).expect("ada");
        assert_eq!(j.hari_tertunda(), 40, "tertunda 40 hari");
    }

    let pesan = Arc::new(StdMutex::new(Vec::new()));
    assert!(
        jalankan_siklus_arsip(&db, &PublisherTiruan(pesan.clone()))
            .await
            .expect("siklus")
    );
    let terbit = pesan.lock().unwrap().clone();
    assert!(
        terbit.iter().all(|(q, _)| q == ANTREAN_ARSIP),
        "semua pesan ke {ANTREAN_ARSIP}"
    );
    for id in [b.lama, b.setengah] {
        assert_eq!(
            terbit.iter().filter(|(_, p)| *p == id).count(),
            1,
            "tepat satu pesan untuk {id}"
        );
    }
    for id in [b.baru, b.selesai, b.tertunda, b.macet] {
        assert!(
            terbit.iter().all(|(_, p)| *p != id),
            "{id} tidak boleh terbit"
        );
    }
    b.bersihkan().await;
}

#[tokio::test]
#[ignore]
async fn kadens_membuang_siklus_yang_belum_genap_lima_belas_menit() {
    let b = Bahan::buat().await;
    let pesan = Arc::new(StdMutex::new(Vec::new()));
    let jadwal = ArsipJadwal::baru(
        pool("POOLROUTER_TEST_DATABASE_URL_CONTROLLER").await,
        PublisherTiruan(pesan.clone()),
    );
    let t0 = chrono::Utc::now();
    assert_eq!(jadwal.jalankan(t0).await, Ok(true), "t0 terbit");
    let n = pesan.lock().unwrap().len();
    assert!(n >= 2);
    assert_eq!(
        jadwal.jalankan(t0 + chrono::Duration::minutes(14)).await,
        Ok(false),
        "14 menit: dilewati"
    );
    assert_eq!(pesan.lock().unwrap().len(), n);
    assert_eq!(
        jadwal.jalankan(t0 + chrono::Duration::minutes(16)).await,
        Ok(true),
        "16 menit: terbit lagi"
    );
    assert!(pesan.lock().unwrap().len() > n);
    b.bersihkan().await;
}

/// S7: the controller expires restores by itself, without any archive lane. A ready request past its expiry and a failed one
/// older than 14 days lose their restored rows and pseudonyms; a valid one and a recent failure stay.
#[tokio::test]
#[ignore]
async fn controller_mengedaluwarsakan_restore_tanpa_jalur_arsip_worker() {
    let su = pool("POOLROUTER_TEST_DATABASE_URL_SU").await;
    let db = pool("POOLROUTER_TEST_DATABASE_URL_CONTROLLER").await;
    let provider = Uuid::now_v7();
    let auditor = Uuid::now_v7();
    // (status, diminta N hari lalu, kedaluwarsa dalam N jam, diharapkan kedaluwarsa)
    let kasus = [
        ("siap", 15, Some(-1), true),
        ("siap", 1, Some(300), false),
        ("gagal", 15, None, true),
        ("gagal", 1, None, false),
    ];
    let mut id = Vec::new();
    let mut tx = su.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO provider (provider_id, nama, data_balikan_aktif) VALUES ($1, $2, false)",
    )
    .bind(provider)
    .bind(format!("uji-restore-kedaluwarsa-{provider}"))
    .execute(&mut *tx)
    .await
    .unwrap();
    for (status, hari, jam, _) in kasus {
        let restore_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO arsip_restore_permintaan (restore_id, diminta_oleh, audit_id, provider_id, rentang_mulai, rentang_selesai,
                nik_hmac_per_versi, nik_tersamar, alasan, status, diminta_at, mulai_at, siap_at, kedaluwarsa_at, jumlah_baris_pulih)
             VALUES ($1, $2, $3, $4, '2026-01-01', '2026-01-02', '[]'::jsonb, '0042', 'uji kedaluwarsa controller', $5,
                now() - make_interval(days => $6), now() - make_interval(days => $6),
                CASE WHEN $5 = 'siap' THEN now() - make_interval(days => $6) END,
                CASE WHEN $5 = 'siap' THEN now() + make_interval(hours => $7) END, 0)",
        )
        .bind(restore_id)
        .bind(auditor)
        .bind(Uuid::now_v7())
        .bind(provider)
        .bind(status)
        .bind(hari)
        .bind(jam.unwrap_or(0))
        .execute(&mut *tx)
        .await
        .unwrap();
        id.push(restore_id);
    }
    tx.commit().await.unwrap();

    // One cycle takes at most 50 requests, oldest first, and the shared test database may hold older ones that are due
    // (other tests leave failed requests behind): run cycles until nothing is due, as the scheduler does every 10 minutes.
    let mut n = 0;
    for _ in 0..20 {
        let siklus = kedaluwarsakan_restore(&db).await.expect("kedaluwarsa");
        n += siklus;
        if siklus == 0 {
            break;
        }
    }
    assert!(n >= 2, "paling sedikit dua restore jatuh tempo, dapat {n}");
    for (restore_id, (status, _, _, harus)) in id.iter().zip(kasus) {
        let sekarang: (String, bool) = sqlx::query_as(
            "SELECT status, nik_hmac_per_versi IS NULL FROM arsip_restore_permintaan WHERE restore_id = $1",
        )
        .bind(restore_id)
        .fetch_one(&su)
        .await
        .unwrap();
        if harus {
            assert_eq!(
                sekarang,
                ("kedaluwarsa".to_owned(), true),
                "{status}: harus kedaluwarsa"
            );
        } else {
            assert_eq!(sekarang.0, status, "{status}: tidak boleh disentuh");
            assert!(!sekarang.1, "{status}: HMAC tidak boleh dikosongkan");
        }
    }
    // the job keeps its own cadence: the second run inside the interval does nothing
    let jadwal = RestoreKedaluwarsa::baru(db.clone());
    let t0 = chrono::Utc::now();
    let _ = jadwal.jalankan(t0).await.expect("siklus");
    assert_eq!(
        jadwal.jalankan(t0 + chrono::Duration::minutes(5)).await,
        Ok(false),
        "5 menit: dilewati"
    );

    let mut tx = su.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM arsip_restore_permintaan WHERE provider_id = $1")
        .bind(provider)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM provider WHERE provider_id = $1")
        .bind(provider)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

/// A provider whose unit is `online_dihapus` but has rows data balikan held back (items in batches that are not accepted) is
/// published to the archive queue only once one of those rows can be released, and once even when it also has a unit to
/// archive. The controller only reads the list (`fn_arsip_lepas_kandidat`); it cannot release anything itself.
#[tokio::test]
#[ignore]
async fn menerbitkan_provider_yang_barisnya_boleh_dilepas_dan_tidak_selama_masih_ditahan() {
    // The process recorder is installed by the first call: take it before the cycle sets the gauge.
    let metrik = poolrouter_core::runtime::handle_metrik();
    let su = pool("POOLROUTER_TEST_DATABASE_URL_SU").await;
    let db = pool("POOLROUTER_TEST_DATABASE_URL_CONTROLLER").await;
    let provider = Uuid::now_v7();
    let mut kode = [Uuid::now_v7(), Uuid::now_v7()];
    kode.sort();
    let batch = Uuid::now_v7();
    let mut tx = su.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO provider (provider_id, nama, data_balikan_aktif) VALUES ($1, $2, false)",
    )
    .bind(provider)
    .bind(format!("uji-arsip-lepas-{provider}"))
    .execute(&mut *tx)
    .await
    .unwrap();
    for (i, k) in kode.iter().enumerate() {
        sqlx::query(
            "INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id,
                downstream_endpoint_id, provider_config_version, endpoint_config_version, nik, requested_at, status_akses,
                log_mode, worker_id, archived_at)
             VALUES ($1, $2, 1, $3, $4, $5, $6, 1, 1, '0000000000000201',
                (((now() AT TIME ZONE 'Asia/Jakarta')::date - 130)::timestamp + interval '10 hours' + ($7::int * interval '1 minute')) AT TIME ZONE 'Asia/Jakarta',
                'berhasil', 'metadata_only', 'w-uji', now())",
        )
        .bind(k)
        .bind(Uuid::now_v7())
        .bind(provider)
        .bind(Uuid::now_v7())
        .bind(Uuid::now_v7())
        .bind(Uuid::now_v7())
        .bind(i as i32)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO arsip_manifest (manifest_id, tabel_sumber, provider_id, tanggal_wib, objek_kunci, format, versi_contract, jumlah_baris,
            kode_transaksi_min, kode_transaksi_maks, sha256, ukuran_byte, kunci_hmac_versi, nik_mode, payload_mode, status, diverifikasi_at,
            online_dihapus_at, jumlah_dikecualikan_h02)
         VALUES ($1, 'transaction_log', $2, (now() AT TIME ZONE 'Asia/Jakarta')::date - 130, $3, 'parquet-zstd-1', '0.9.5', 2,
            $4, $5, repeat('a', 64), 10, 1, 'plaintext', 'plaintext', 'online_dihapus', now(), now(), 2)",
    )
    .bind(Uuid::now_v7())
    .bind(provider)
    .bind(format!("arsip/uji/{provider}.parquet"))
    .bind(kode[0])
    .bind(kode[1])
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO data_balikan_batch (batch_id, provider_id, pemicu, periode_mulai_at, periode_selesai_at, jumlah_item, status,
            jadwal_kirim_at, payload_hash, config_ref_version)
         VALUES ($1, $2, 'periode', now(), now(), 2, 'disusun', now(), repeat('b', 64), 1)",
    )
    .bind(batch)
    .bind(provider)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO data_balikan_item (batch_id, request_id, kode_transaksi, nik, field_input, field_metadata, requested_at)
         SELECT $1, request_id, kode_transaksi, nik, '{}', '{}', requested_at FROM transaction_log WHERE provider_id = $2",
    )
    .bind(batch)
    .bind(provider)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let terbit = |pesan: &Arc<StdMutex<Vec<(String, Uuid)>>>| {
        pesan
            .lock()
            .unwrap()
            .iter()
            .filter(|(q, p)| q == ANTREAN_ARSIP && *p == provider)
            .count()
    };

    // held: the batch is open, so nothing to release and nothing to publish
    assert!(
        !provider_lepas_kandidat(&db)
            .await
            .expect("kueri")
            .contains(&provider)
    );
    let pesan = Arc::new(StdMutex::new(Vec::new()));
    jalankan_siklus_arsip(&db, &PublisherTiruan(pesan.clone()))
        .await
        .expect("siklus");
    assert_eq!(terbit(&pesan), 0, "masih ditahan: tidak diterbitkan");

    // the batch is accepted: both rows can go
    sqlx::query("UPDATE data_balikan_batch SET status = 'diterima', diterima_at = now() WHERE batch_id = $1")
        .bind(batch)
        .execute(&su)
        .await
        .unwrap();
    assert!(
        provider_lepas_kandidat(&db)
            .await
            .expect("kueri")
            .contains(&provider)
    );
    let pesan = Arc::new(StdMutex::new(Vec::new()));
    jalankan_siklus_arsip(&db, &PublisherTiruan(pesan.clone()))
        .await
        .expect("siklus");
    assert_eq!(terbit(&pesan), 1, "diterbitkan sekali untuk pelepasan");

    // the same provider also has a unit to archive: still one message, and the lag is published
    let mut tx = su.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id,
            downstream_endpoint_id, provider_config_version, endpoint_config_version, nik, requested_at, status_akses, log_mode, worker_id)
         SELECT $1, $2, 1, $3, $4, $5, $6, 1, 1, '0000000000000201',
            (((now() AT TIME ZONE 'Asia/Jakarta')::date - 140)::timestamp + interval '10 hours') AT TIME ZONE 'Asia/Jakarta',
            'berhasil', 'metadata_only', 'w-uji'",
    )
    .bind(Uuid::now_v7())
    .bind(Uuid::now_v7())
    .bind(provider)
    .bind(Uuid::now_v7())
    .bind(Uuid::now_v7())
    .bind(Uuid::now_v7())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let pesan = Arc::new(StdMutex::new(Vec::new()));
    jalankan_siklus_arsip(&db, &PublisherTiruan(pesan.clone()))
        .await
        .expect("siklus");
    assert_eq!(terbit(&pesan), 1, "satu pesan walau ada dua alasan");
    let keluaran = metrik.render();
    let hari: f64 = keluaran
        .lines()
        .find_map(|l| l.strip_prefix("poolrouter_arsip_tertunda_hari "))
        .expect("gauge tertunda")
        .trim()
        .parse()
        .unwrap();
    assert!(
        hari >= 50.0,
        "satuan 140 hari lalu, jendela 90 hari: {hari}"
    );

    let mut tx = su.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    for sql in [
        "DELETE FROM data_balikan_item WHERE batch_id = $1",
        "DELETE FROM data_balikan_batch WHERE batch_id = $1",
    ] {
        sqlx::query(sql)
            .bind(batch)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    for sql in [
        "DELETE FROM arsip_manifest WHERE provider_id = $1",
        "DELETE FROM transaction_log WHERE provider_id = $1",
        "DELETE FROM provider WHERE provider_id = $1",
    ] {
        sqlx::query(sql)
            .bind(provider)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
}
