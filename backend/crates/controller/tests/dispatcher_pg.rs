//! Dispatcher di atas PostgreSQL dan Redis nyata (ARC-70, AC-7–AC-11, seam
//! CW10: `jalankan_putaran` dipanggil sebagai fungsi).
//!
//! Dijalankan `make -C backend uji-pg` lewat `cargo test -p
//! poolrouter-controller -- --ignored`. Kode yang diuji memakai role
//! `pr_controller`; fixture ditulis superuser. Skrip Lua dan `KuotaStore`
//! tidak di-mock. Publisher adalah perekam (bukan RabbitMQ): suite uji-pg tidak
//! menyalakan broker, dan kontrak broker milik ARC-68.

mod umum;

use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::Utc;
use poolrouter_controller::dispatcher::{
    JedaTetap, KonfigurasiPutaran, PemilihDispatch, RingkasanPutaran, SumberJeda, jalankan_putaran,
    sql_calon_rute,
};
use poolrouter_controller::reconciler::{KonfigurasiReconciler, jalankan_siklus_reconciler};
use poolrouter_core::kuota::store::KuotaStore;
use poolrouter_core::queue::{JobPublisher, QueueError, nama_antrean_upstream};
use poolrouter_core::retry::AcakBatasAtas;
use poolrouter_core::runtime::handle_metrik;
use poolrouter_core::rute::sehat::{HasilSehat, KonfigurasiSehat};
use poolrouter_core::rute::{AcakRuteAwsLc, KursorRute};
use sqlx::PgPool;
use umum::*;
use uuid::Uuid;

/// Satu putaran dengan pemilih rute baru. Satu rute tidak memakainya; uji multi rute memakai urutan `urutan` (bawaan).
async fn putar<K: KuotaStore, P: JobPublisher>(
    db: &PgPool,
    kuota: &K,
    publisher: &P,
    jeda: &dyn SumberJeda,
    konf: &KonfigurasiPutaran,
    sekarang: chrono::DateTime<Utc>,
) -> Result<RingkasanPutaran, String> {
    let acak = AcakRuteAwsLc;
    let kursor = KursorRute::baru();
    let pemilih = PemilihDispatch {
        acak: &acak,
        kursor: &kursor,
    };
    jalankan_putaran(db, kuota, publisher, jeda, &pemilih, konf, sekarang).await
}

fn konf(pool: Uuid) -> KonfigurasiPutaran {
    KonfigurasiPutaran {
        batas_per_pool: 5_000,
        batas_waktu: Duration::from_secs(5),
        saring_pool: Some(vec![pool]),
    }
}

/// Putaran berulang sampai `target` request terkirim, putaran berhenti tanpa
/// kemajuan karena alasan selain rate, atau batas waktu habis.
async fn kirim_sampai<P: JobPublisher>(
    db: &PgPool,
    kuota: &Kuota,
    publisher: &P,
    jeda: &JedaTetap,
    pool: Uuid,
    target: usize,
    batas: Duration,
) -> Vec<RingkasanPutaran> {
    let mulai = Instant::now();
    let mut semua = Vec::new();
    let mut total = 0;
    while total < target && mulai.elapsed() < batas {
        let r = putar(db, kuota, publisher, jeda, &konf(pool), Utc::now())
            .await
            .expect("putaran dispatcher");
        total += r.dikirim.len();
        let tunggu = r.tunggu_mikro;
        let kosong = r.dikirim.is_empty();
        semua.push(r);
        match tunggu {
            Some(t) => {
                tokio::time::sleep(Duration::from_micros(t.clamp(1_000, 1_000_000) as u64)).await
            }
            None if kosong => break,
            None => {}
        }
    }
    semua
}

async fn status_semua(su: &PgPool, ids: &[Uuid]) -> Vec<String> {
    let mut hasil = Vec::new();
    for id in ids {
        hasil.push(baca(su, *id).await.status);
    }
    hasil
}

/// Korelasi peringkat Spearman antara urutan masuk (urutan NIK) dan urutan
/// kirim.
fn spearman(urutan_kirim: &[usize]) -> f64 {
    let n = urutan_kirim.len() as f64;
    let d2: f64 = urutan_kirim
        .iter()
        .enumerate()
        .map(|(peringkat, asal)| {
            let d = peringkat as f64 - *asal as f64;
            d * d
        })
        .sum();
    1.0 - 6.0 * d2 / (n * (n * n - 1.0))
}

#[tokio::test]
#[ignore]
async fn ac7_prioritas_dulu_lalu_acak_k05_tanpa_korelasi_nik() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;

    // 1.000 request prioritas 2 dengan NIK sintetis berurutan, lalu 20 request
    // prioritas 1 yang masuk paling akhir.
    let mut rendah = Vec::new();
    for i in 0..1_000u32 {
        let r = Req {
            prioritas: 2,
            nik: Some(format!("00{i:014}")),
            ..Req::queued()
        };
        rendah.push(buat_request(&su, &g, &r).await);
    }
    // `prioritas_efektif <= prioritas` (AG-01): prioritas 1 = paling tinggi.
    let mut tinggi = Vec::new();
    for _ in 0..20 {
        tinggi.push(buat_request(&su, &g, &Req::queued()).await);
    }
    // Request dengan `not_before` di masa depan tidak boleh ikut.
    let ditunda = buat_request(&su, &g, &Req::queued()).await;
    sqlx::query("UPDATE request SET not_before = now() + interval '1 hour' WHERE request_id = $1")
        .bind(ditunda)
        .execute(&su)
        .await
        .expect("set not_before");

    let kuota = siapkan_redis(&db).await;
    let perekam = Perekam::default();
    kirim_sampai(
        &db,
        &kuota,
        &perekam,
        &JedaTetap(0),
        g.upool_id,
        1_020,
        Duration::from_secs(90),
    )
    .await;

    let terkirim = perekam.id();
    assert_eq!(
        terkirim.len(),
        1_020,
        "semua request siap terkirim tepat sekali"
    );
    let unik: std::collections::HashSet<_> = terkirim.iter().collect();
    assert_eq!(unik.len(), 1_020, "tidak ada publish ganda");
    assert!(
        !terkirim.contains(&ditunda),
        "not_before di masa depan dilewati"
    );
    assert!(
        perekam
            .0
            .lock()
            .unwrap()
            .iter()
            .all(|(q, _, _)| *q == nama_antrean_upstream(g.upool_id)),
        "queue diturunkan dari upstream_pool_id"
    );

    // Prioritas tinggi selalu sebelum prioritas rendah.
    let posisi = |id: &Uuid| terkirim.iter().position(|x| x == id).unwrap();
    let akhir_tinggi = tinggi.iter().map(posisi).max().unwrap();
    let awal_rendah = rendah.iter().map(posisi).min().unwrap();
    assert!(
        akhir_tinggi < awal_rendah,
        "prioritas 1 harus habis sebelum prioritas 2 ({akhir_tinggi} vs {awal_rendah})"
    );

    // K-05: urutan kirim tidak berkorelasi dengan urutan NIK.
    let indeks_rendah: std::collections::HashMap<Uuid, usize> =
        rendah.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    let urutan: Vec<usize> = terkirim
        .iter()
        .filter_map(|id| indeks_rendah.get(id).copied())
        .collect();
    let rho = spearman(&urutan);
    println!("ac7: rho Spearman urutan NIK vs urutan kirim = {rho:.4}");
    assert!(rho.abs() < 0.1, "|rho| harus < 0,1, dapat {rho}");

    // AC-9: status `dispatched`, upstream terisi, satu baris history per request.
    let contoh = baca(&su, rendah[0]).await;
    assert_eq!(contoh.status, "dispatched");
    assert_eq!(contoh.upstream_pool_id, Some(g.upool_id));
    let h = history(&su, rendah[0]).await;
    assert_eq!(h.len(), 2);
    assert_eq!(h[1].0.as_deref(), Some("queued"));
    assert_eq!(h[1].1, "dispatched");
    // Slot dipegang untuk percobaan pertama (`attempt_count + 1`).
    assert!(ada_slot(g.upool_id, rendah[0], 1).await);
}

#[tokio::test]
#[ignore]
async fn ac8_kuota_efektif_menolak_dan_request_tetap_queued() {
    let su = pool_su().await;
    let db = pool_controller().await;
    // floor(6 * (1 - 0,1)) = 5.
    let g = buat_graf(
        &su,
        &OpsiGraf {
            kuota_harian: 6,
            margin: "0.100",
            ..OpsiGraf::default()
        },
    )
    .await;
    let mut ids = Vec::new();
    for _ in 0..10 {
        ids.push(buat_request(&su, &g, &Req::queued()).await);
    }
    let kuota = siapkan_redis(&db).await;
    let perekam = Perekam::default();
    kirim_sampai(
        &db,
        &kuota,
        &perekam,
        &JedaTetap(0),
        g.upool_id,
        10,
        Duration::from_secs(10),
    )
    .await;

    let status = status_semua(&su, &ids).await;
    let dispatched = status.iter().filter(|s| *s == "dispatched").count();
    let queued = status.iter().filter(|s| *s == "queued").count();
    assert_eq!(dispatched, 5, "token hanya sebanyak kuota efektif");
    assert_eq!(queued, 5, "yang ditolak tetap queued, tanpa transisi");
    assert_eq!(perekam.id().len(), 5, "tanpa publish untuk yang ditolak");
    for id in ids.iter().filter(|id| !perekam.id().contains(id)) {
        assert_eq!(history(&su, *id).await.len(), 1, "tanpa baris history baru");
    }
}

#[tokio::test]
#[ignore]
async fn ac8_redis_belum_siap_tidak_ada_token() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    let id = buat_request(&su, &g, &Req::queued()).await;
    let kuota = siapkan_redis(&db).await;

    let mut k = klien_redis()
        .get_multiplexed_async_connection()
        .await
        .expect("redis");
    redis::cmd("DEL")
        .arg("pr:siap")
        .query_async::<()>(&mut k)
        .await
        .expect("hapus pr:siap");

    let perekam = Perekam::default();
    let r = putar(
        &db,
        &kuota,
        &perekam,
        &JedaTetap(0),
        &konf(g.upool_id),
        Utc::now(),
    )
    .await
    .expect("putaran");
    assert!(r.redis_tidak_siap, "belum_siap = fail-closed");
    assert!(r.dikirim.is_empty());
    assert!(perekam.id().is_empty());
    assert_eq!(baca(&su, id).await.status, "queued");

    // Pulihkan untuk uji berikutnya.
    siapkan_redis(&db).await;
}

#[tokio::test]
#[ignore]
async fn ac8_retry_budget_habis_melewati_retry_tapi_request_baru_jalan() {
    let su = pool_su().await;
    let db = pool_controller().await;
    // rasio 0 dan minimum 0: budget retry selalu habis.
    let g = buat_graf(
        &su,
        &OpsiGraf {
            retry_rasio: "0.000",
            retry_min: 0,
            ..OpsiGraf::default()
        },
    )
    .await;
    let mut retry = Vec::new();
    for _ in 0..3 {
        retry.push(
            buat_request(
                &su,
                &g,
                &Req {
                    attempt: 1,
                    ..Req::queued()
                },
            )
            .await,
        );
    }
    let mut baru = Vec::new();
    for _ in 0..3 {
        baru.push(buat_request(&su, &g, &Req::queued()).await);
    }
    let kuota = siapkan_redis(&db).await;
    let perekam = Perekam::default();
    let ringkasan = kirim_sampai(
        &db,
        &kuota,
        &perekam,
        &JedaTetap(0),
        g.upool_id,
        6,
        Duration::from_secs(5),
    )
    .await;

    for id in &baru {
        assert_eq!(
            baca(&su, *id).await.status,
            "dispatched",
            "request baru tetap jalan"
        );
    }
    for id in &retry {
        assert_eq!(baca(&su, *id).await.status, "queued", "retry dilewati");
    }
    assert!(ringkasan.iter().map(|r| r.dilewati_retry).sum::<usize>() >= 3);
}

#[tokio::test]
#[ignore]
async fn ac9_publish_gagal_tidak_rollback_lalu_reconciler_memulihkan() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    let mut ids = Vec::new();
    for _ in 0..4 {
        ids.push(buat_request(&su, &g, &Req::queued()).await);
    }
    let kuota = siapkan_redis(&db).await;
    let sekarang = Utc::now();
    let r = putar(
        &db,
        &kuota,
        &PublisherGagal,
        &JedaTetap(0),
        &konf(g.upool_id),
        sekarang,
    )
    .await
    .expect("putaran");
    assert_eq!(r.publish_gagal, 4);
    for id in &ids {
        assert_eq!(
            baca(&su, *id).await.status,
            "dispatched",
            "status tidak di-rollback"
        );
        assert!(ada_slot(g.upool_id, *id, 1).await, "slot dipegang");
    }

    // AC-22: lewat 2 menit, reconciler mengembalikan ke queued dan melepas slot.
    let r = jalankan_siklus_reconciler(
        &db,
        Some(&kuota),
        &AcakBatasAtas,
        // Database uji dipakai bersama: request `dispatched` milik uji lain
        // juga terpilih, jadi batasnya dinaikkan supaya fixture ini pasti
        // masuk satu siklus.
        &KonfigurasiReconciler {
            batas_baris: 100_000,
            ..KonfigurasiReconciler::default()
        },
        sekarang + chrono::Duration::seconds(121),
    )
    .await
    .expect("reconciler");
    for id in &ids {
        assert!(r.dikembalikan.contains(id));
        assert_eq!(baca(&su, *id).await.status, "queued");
        assert!(!ada_slot(g.upool_id, *id, 1).await, "slot dilepas");
    }

    // Dispatcher mem-publish ulang.
    let perekam = Perekam::default();
    kirim_sampai(
        &db,
        &kuota,
        &perekam,
        &JedaTetap(0),
        g.upool_id,
        4,
        Duration::from_secs(5),
    )
    .await;
    for id in &ids {
        assert!(perekam.id().contains(id), "di-publish ulang");
        assert_eq!(baca(&su, *id).await.status, "dispatched");
    }
}

#[tokio::test]
#[ignore]
async fn ac10_jeda_di_dalam_slot_dan_tidak_lebih_dari_10_per_detik() {
    let su = pool_su().await;
    let db = pool_controller().await;
    // 10 TPS tanpa burst: satu token per 100 ms.
    let g = buat_graf(
        &su,
        &OpsiGraf {
            parameter: serde_json::json!({
                "rate": { "tps": { "t_mikro": 100_000, "burst": 1 } },
                "maks_konkurensi": 1_000
            }),
            ..OpsiGraf::default()
        },
    )
    .await;
    // Ukuran dipilih 30 request (± 3 s jam dinding), bukan 1.000 (± 100 s):
    // skrip GCRA memakai jam Redis, jadi uji ini tidak bisa dipercepat.
    for _ in 0..30 {
        buat_request(&su, &g, &Req::queued()).await;
    }
    let kuota = siapkan_redis(&db).await;
    let perekam = Perekam::default();
    // Jeda tetap 60 ms (< 100 ms slot): jeda ditarik di dalam slot token, jadi
    // throughput tetap ditentukan rate.
    kirim_sampai(
        &db,
        &kuota,
        &perekam,
        &JedaTetap(60_000),
        g.upool_id,
        30,
        Duration::from_secs(20),
    )
    .await;

    let waktu: Vec<Instant> = perekam
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|(_, _, t)| *t)
        .collect();
    assert_eq!(waktu.len(), 30);
    // Jendela bergulir 1 s (toleransi jam 5 ms untuk latensi Rust-Redis).
    let jendela = Duration::from_millis(995);
    let maks = waktu
        .iter()
        .map(|a| {
            waktu
                .iter()
                .filter(|b| **b >= *a && **b - *a < jendela)
                .count()
        })
        .max()
        .unwrap();
    println!("ac10: maks publish per detik bergulir = {maks}");
    assert!(maks <= 10, "maksimal 10 per detik bergulir, dapat {maks}");
    let durasi = *waktu.last().unwrap() - waktu[0];
    assert!(
        durasi >= Duration::from_millis(2_700),
        "30 token pada 10 TPS butuh >= 2,9 s, dapat {durasi:?}"
    );
}

/// Perekam rentang jeda yang diminta dispatcher; mengembalikan batas bawahnya.
#[derive(Default)]
struct PerekamJeda(Mutex<Vec<(i64, i64)>>);

impl SumberJeda for PerekamJeda {
    fn jeda_mikro(&self, min_mikro: i64, maks_mikro: i64) -> i64 {
        self.0.lock().unwrap().push((min_mikro, maks_mikro));
        min_mikro
    }
}

/// ARC-233: `jeda_acak_min_mikro` dari `parameter_dispatch` sampai ke
/// `SumberJeda` sebagai batas bawah, dan `JedaTetap` tidak bisa turun di
/// bawahnya.
#[tokio::test]
#[ignore]
async fn arc233_jeda_min_dari_parameter_dispatch_sampai_ke_dispatcher() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(
        &su,
        &OpsiGraf {
            parameter: serde_json::json!({
                "rate": { "tps": { "t_mikro": 1_000, "burst": 1_000 } },
                "maks_konkurensi": 1_000,
                "jeda_acak_min_mikro": 400,
                "jeda_acak_maks_mikro": 800
            }),
            ..OpsiGraf::default()
        },
    )
    .await;
    for _ in 0..3 {
        buat_request(&su, &g, &Req::queued()).await;
    }
    let kuota = siapkan_redis(&db).await;
    let perekam = Perekam::default();
    let jeda = PerekamJeda::default();
    let r = putar(&db, &kuota, &perekam, &jeda, &konf(g.upool_id), Utc::now())
        .await
        .expect("putaran dispatcher");
    assert_eq!(r.dikirim.len(), 3);
    assert_eq!(*jeda.0.lock().unwrap(), vec![(400, 800); 3]);
    assert_eq!(JedaTetap(0).jeda_mikro(400, 800), 400, "tidak di bawah min");
}

#[tokio::test]
#[ignore]
async fn ac11_dua_dispatcher_paralel_tanpa_dispatch_ganda_dan_dalam_kuota() {
    let su = pool_su().await;
    let db = pool_controller().await;
    // floor(25 * 0,8) = 20.
    let g = buat_graf(
        &su,
        &OpsiGraf {
            kuota_harian: 25,
            margin: "0.200",
            ..OpsiGraf::default()
        },
    )
    .await;
    let mut ids = Vec::new();
    for _ in 0..50 {
        ids.push(buat_request(&su, &g, &Req::queued()).await);
    }
    let kuota_a = siapkan_redis(&db).await;
    let kuota_b = Kuota::baru(
        klien_redis()
            .get_multiplexed_async_connection()
            .await
            .expect("redis b"),
    )
    .await
    .expect("store b");
    // Tunggu bucket rate terisi (rebuild memulai bucket kosong).
    tokio::time::sleep(Duration::from_millis(1_200)).await;

    let (pa, pb) = (Perekam::default(), Perekam::default());
    let jeda = JedaTetap(0);
    let (ra, rb) = tokio::join!(
        kirim_sampai(
            &db,
            &kuota_a,
            &pa,
            &jeda,
            g.upool_id,
            50,
            Duration::from_secs(5)
        ),
        kirim_sampai(
            &db,
            &kuota_b,
            &pb,
            &jeda,
            g.upool_id,
            50,
            Duration::from_secs(5)
        ),
    );
    assert!(!ra.is_empty() && !rb.is_empty());

    let mut semua = pa.id();
    semua.extend(pb.id());
    let unik: std::collections::HashSet<_> = semua.iter().collect();
    assert_eq!(
        unik.len(),
        semua.len(),
        "setiap request di-dispatch paling banyak sekali"
    );
    assert!(
        semua.len() <= 20,
        "token tidak melampaui kuota efektif: {}",
        semua.len()
    );
    let dispatched = status_semua(&su, &ids)
        .await
        .into_iter()
        .filter(|s| s == "dispatched")
        .count();
    assert_eq!(dispatched, semua.len(), "status sama dengan publish");
    for id in &semua {
        let h = history(&su, *id).await;
        assert_eq!(
            h.iter().filter(|b| b.1 == "dispatched").count(),
            1,
            "tepat satu transisi per request"
        );
    }
}

/// Graf kedua yang ikut upstream pool `g` lewat downstream pool dan endpoint
/// baru (F0 mengizinkan banyak downstream pool ke satu upstream pool).
async fn tambah_downstream_pool(su: &PgPool, g: &Graf) -> Graf {
    let d = Graf {
        dpool_id: Uuid::now_v7(),
        endpoint_id: Uuid::now_v7(),
        ..*g
    };
    sqlx::query(
        "INSERT INTO downstream_pool (downstream_pool_id, nama, prioritas, ttl_antrean_detik)
         VALUES ($1, $2, 1, 3600)",
    )
    .bind(d.dpool_id)
    .bind(format!("arc229-{}", d.dpool_id.simple()))
    .execute(su)
    .await
    .expect("downstream_pool");
    buat_endpoint(su, &d, d.endpoint_id).await;
    sqlx::query(
        "INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) VALUES ($1, $2)",
    )
    .bind(d.dpool_id)
    .bind(d.upool_id)
    .execute(su)
    .await
    .expect("downstream_pool_rute");
    d
}

#[tokio::test]
#[ignore]
async fn kandidat_urut_prioritas_lintas_downstream_pool_dan_hanya_milik_pool_ini() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let g1 = buat_graf(&su, &OpsiGraf::default()).await;
    let g2 = tambah_downstream_pool(&su, &g1).await;
    let lain = buat_graf(&su, &OpsiGraf::default()).await;

    // Prioritas 2 di downstream pool pertama, prioritas 1 di yang kedua, dan
    // satu request menunggu retry (upstream_pool_id terisi) prioritas 1.
    let mut rendah = Vec::new();
    for _ in 0..3 {
        let r = Req {
            prioritas: 2,
            ..Req::queued()
        };
        rendah.push(buat_request(&su, &g1, &r).await);
    }
    let mut tinggi = Vec::new();
    for _ in 0..3 {
        tinggi.push(buat_request(&su, &g2, &Req::queued()).await);
    }
    let retry = buat_request(
        &su,
        &g1,
        &Req {
            attempt: 1,
            ..Req::queued()
        },
    )
    .await;
    tinggi.push(retry);

    // Bukan milik pool ini: antrean upstream pool lain, dan request yang
    // menunggu retry di upstream pool lain walau downstream pool-nya sama.
    let asing = buat_request(&su, &lain, &Req::queued()).await;
    let g_campur = Graf {
        upool_id: lain.upool_id,
        provider_id: lain.provider_id,
        ..g1
    };
    let retry_asing = buat_request(
        &su,
        &g_campur,
        &Req {
            attempt: 1,
            ..Req::queued()
        },
    )
    .await;

    let kuota = siapkan_redis(&db).await;
    let perekam = Perekam::default();
    kirim_sampai(
        &db,
        &kuota,
        &perekam,
        &JedaTetap(0),
        g1.upool_id,
        7,
        Duration::from_secs(10),
    )
    .await;

    let terkirim = perekam.id();
    assert_eq!(terkirim.len(), 7, "hanya tujuh request milik pool ini");
    let himpunan = |ids: &[Uuid]| {
        ids.iter()
            .copied()
            .collect::<std::collections::HashSet<Uuid>>()
    };
    assert_eq!(
        himpunan(&terkirim[..4]),
        himpunan(&tinggi),
        "prioritas 1 lintas downstream pool dan retry habis dulu"
    );
    assert_eq!(himpunan(&terkirim[4..]), himpunan(&rendah));
    for id in [asing, retry_asing] {
        assert_eq!(baca(&su, id).await.status, "queued", "bukan milik pool ini");
    }
}

/// Isi antrean `n` request `queued` untuk satu downstream pool lewat satu
/// INSERT. Prioritas berputar 1..3. Tanpa history: dipakai di dalam transaksi
/// yang di-rollback, jadi tidak ada sisa di database uji bersama.
async fn isi_antrean(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    g: &Graf,
    n: i64,
    attempt: i32,
) {
    sqlx::query(
        "INSERT INTO request
                (request_id, client_id, credential_id, downstream_endpoint_id, downstream_pool_id,
                 provider_id, upstream_pool_id, provider_config_version, endpoint_config_version,
                 mode, prioritas, prioritas_efektif, status, metadata, input_payload, received_at,
                 attempt_count, ttl_expires_at, dispatch_key)
         SELECT gen_random_uuid(), $1, $2, $3, $4, $5, CASE WHEN $7::int > 0 THEN $6::uuid END, 1, 1,
                'async', 1 + (i % 3), 1 + (i % 3), 'queued', '{}'::jsonb,
                '{\"nik\": \"0012345678901234\"}'::jsonb, now(), $7::int, now() + interval '1 hour',
                gen_random_uuid()
           FROM generate_series(1, $8::bigint) AS i",
    )
    .bind(g.client_id)
    .bind(g.kredensial_id)
    .bind(g.endpoint_id)
    .bind(g.dpool_id)
    .bind(g.provider_id)
    .bind(g.upool_id)
    .bind(attempt)
    .bind(n)
    .execute(&mut **tx)
    .await
    .expect("isi antrean");
}

/// Rencana kueri kandidat, dibaca sebagai teks, untuk rencana khusus (nilai
/// terikat) dan rencana generik (sqlx menyimpan statement per koneksi, dan
/// PostgreSQL pindah ke rencana generik setelah lima eksekusi).
async fn rencana_calon(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, mode: &str) -> String {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "SET LOCAL plan_cache_mode = {mode}"
    )))
    .execute(&mut **tx)
    .await
    .expect("plan_cache_mode");
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "PREPARE calon_229 (uuid[], timestamptz, uuid[]) AS {}",
        sql_calon_rute()
    )))
    .execute(&mut **tx)
    .await
    .expect("prepare kueri kandidat");
    // Literal, bukan parameter terikat: EXPLAIN adalah pernyataan utilitas.
    let baris: Vec<(String,)> = sqlx::query_as(sqlx::AssertSqlSafe(
        "EXPLAIN EXECUTE calon_229('{}', now(), '{}')".to_owned(),
    ))
    .fetch_all(&mut **tx)
    .await
    .expect("explain");
    sqlx::query("DEALLOCATE calon_229")
        .execute(&mut **tx)
        .await
        .expect("dealocate");
    baris
        .into_iter()
        .map(|(b,)| b)
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
#[ignore]
async fn kandidat_memakai_request_dispatch_idx_pada_antrean_besar() {
    let su = pool_su().await;
    let g1 = buat_graf(&su, &OpsiGraf::default()).await;
    let g2 = tambah_downstream_pool(&su, &g1).await;
    let g3 = tambah_downstream_pool(&su, &g1).await;
    let lain = buat_graf(&su, &OpsiGraf::default()).await;

    // Semua di dalam satu transaksi superuser yang di-rollback: antrean besar
    // (pool ini tiga downstream pool, ditambah antrean upstream pool lain
    // yang lebih besar dan berprioritas sama) tidak tersisa di database bersama.
    let mut tx = su.begin().await.expect("tx");
    for g in [&g1, &g2, &g3] {
        isi_antrean(&mut tx, g, 10_000, 0).await;
    }
    isi_antrean(&mut tx, &g1, 500, 1).await;
    isi_antrean(&mut tx, &lain, 30_000, 0).await;
    sqlx::query("ANALYZE request")
        .execute(&mut *tx)
        .await
        .expect("analyze");

    for mode in ["force_custom_plan", "force_generic_plan"] {
        let rencana = rencana_calon(&mut tx, mode).await;
        println!("--- rencana {mode}\n{rencana}");
        assert!(
            rencana.contains("request_dispatch_idx"),
            "{mode}: indeks parsial dispatcher tidak dipakai:\n{rencana}"
        );
        assert!(
            !rencana.contains("Seq Scan on request"),
            "{mode}: seq scan pada request:\n{rencana}"
        );
    }
    tx.rollback().await.expect("rollback");
}

// ---------------------------------------------------------------------------
// Multi rute (ADR-0014 D7): satu akun per request. Rute ditulis lewat SQL; admin API masih satu rute.
// ---------------------------------------------------------------------------

fn konf_akun(akun: &[Uuid]) -> KonfigurasiPutaran {
    KonfigurasiPutaran {
        batas_per_pool: 5_000,
        batas_waktu: Duration::from_secs(5),
        saring_pool: Some(akun.to_vec()),
    }
}

/// Akun masuk `istirahat` selama `detik`, lewat `sehat_catat.lua` yang sama dengan produksi.
async fn istirahatkan(kuota: &Kuota, akun: Uuid, detik: u64) {
    kuota
        .catat_sehat(
            &akun.to_string(),
            "uji:1",
            &HasilSehat::RateLimit {
                retry_after: Some(Duration::from_secs(detik)),
            },
            &KonfigurasiSehat::bawaan(),
            1000,
        )
        .await
        .expect("catat_sehat istirahat");
}

/// Akun langsung `terbuka` (401 dari provider).
async fn bukakan(kuota: &Kuota, akun: Uuid) {
    kuota
        .catat_sehat(
            &akun.to_string(),
            "uji:1",
            &HasilSehat::Auth,
            &KonfigurasiSehat::bawaan(),
            1000,
        )
        .await
        .expect("catat_sehat terbuka");
}

/// Akun A tanpa kuota: kuota efektif 1 (`floor(2 * 0,9)`) dan satu percobaan sudah ada di log periode, yang dihitung
/// rebuild sebagai terpakai. B punya kuota. Mengembalikan graf (akun pertama `g.upool_id`) dan B.
async fn a_tanpa_kuota(su: &PgPool) -> (Graf, Uuid) {
    let g = buat_graf(
        su,
        &OpsiGraf {
            kuota_harian: 2,
            margin: "0.100",
            ..OpsiGraf::default()
        },
    )
    .await;
    let selesai = Req {
        status: "done",
        attempt: 1,
        ..Req::queued()
    };
    buat_request(su, &g, &selesai).await;
    let b = tambah_akun(su, &g, &OpsiGraf::default()).await;
    (g, b)
}

/// F-10: request dibooking di B sementara A tanpa kuota. Dispatcher mengirimnya lewat B di putaran pertama; di HEAD
/// hanya rute pertama (A) yang dikuras, jadi request itu tetap `queued`.
#[tokio::test]
#[ignore]
async fn f10_request_dibooking_di_b_saat_a_tanpa_kuota_dikirim_lewat_b_di_putaran_pertama() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let (g, b) = a_tanpa_kuota(&su).await;
    let id = buat_request(
        &su,
        &g,
        &Req {
            antre_upstream_pool_id: Some(b),
            ..Req::queued()
        },
    )
    .await;

    let kuota = siapkan_redis(&db).await;
    assert_eq!((antre(g.upool_id).await, antre(b).await), (0, 1));
    let perekam = Perekam::default();
    let r = putar(
        &db,
        &kuota,
        &perekam,
        &JedaTetap(0),
        &konf_akun(&[g.upool_id, b]),
        Utc::now(),
    )
    .await
    .expect("putaran");

    assert_eq!(r.dikirim, vec![id], "terkirim di putaran pertama");
    let x = baca(&su, id).await;
    assert_eq!(
        (x.status.as_str(), x.upstream_pool_id),
        ("dispatched", Some(b))
    );
    assert_eq!(perekam.0.lock().unwrap()[0].0, nama_antrean_upstream(b));
    assert!(ada_slot(b, id, 1).await && !ada_slot(g.upool_id, id, 1).await);
    // Booking sudah di B: tidak ada yang dipindah.
    assert_eq!((antre(g.upool_id).await, antre(b).await), (0, 1));
}

/// `urutan`: A menerima request sampai rate-nya menolak, sisanya melimpah ke B di putaran yang sama. Counter `antre`
/// mengikuti akun dispatch (booking dipindah), dan rebuild dari PostgreSQL menulis angka yang sama.
#[tokio::test]
#[ignore]
async fn urutan_a_menerima_sampai_rate_menolak_lalu_limpahan_ke_b_di_putaran_yang_sama() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(
        &su,
        &OpsiGraf {
            parameter: serde_json::json!({
                "rate": { "tps": { "t_mikro": 1_000_000, "burst": 2 } },
                "maks_konkurensi": 5_000,
                "timeout_total_upstream_detik": 30
            }),
            ..OpsiGraf::default()
        },
    )
    .await;
    let b = tambah_akun(&su, &g, &OpsiGraf::default()).await;
    let mut ids = Vec::new();
    for _ in 0..5 {
        ids.push(buat_request(&su, &g, &Req::queued()).await);
    }

    let kuota = siapkan_redis(&db).await;
    assert_eq!(
        (antre(g.upool_id).await, antre(b).await),
        (5, 0),
        "tanpa booking: rute pertama"
    );
    let perekam = Perekam::default();
    let r = putar(
        &db,
        &kuota,
        &perekam,
        &JedaTetap(0),
        &konf_akun(&[g.upool_id, b]),
        Utc::now(),
    )
    .await
    .expect("putaran");

    assert_eq!(r.dikirim.len(), 5, "semuanya terkirim di putaran pertama");
    assert!(r.tunggu_mikro.is_some(), "rate A menolak");
    let mut per_akun = (0, 0);
    for id in &ids {
        match baca(&su, *id).await.upstream_pool_id {
            Some(a) if a == g.upool_id => per_akun.0 += 1,
            Some(x) if x == b => per_akun.1 += 1,
            lain => panic!("akun tidak terduga {lain:?}"),
        }
    }
    // Berapa banyak yang muat di burst A bergantung pada cadangan porsi sync; yang dijamin: A dipakai dulu sampai rate
    // menolak, lalu sisanya melimpah ke B, tanpa request yang tertinggal.
    assert_eq!(per_akun.0 + per_akun.1, 5);
    // A terisi dulu: menurut urutan kirim, begitu satu request melimpah ke B tidak ada lagi yang kembali ke A.
    let mut urutan_akun = Vec::new();
    for id in &r.dikirim {
        urutan_akun.push(
            baca(&su, *id)
                .await
                .upstream_pool_id
                .expect("akun dispatch"),
        );
    }
    let pertama_b = urutan_akun
        .iter()
        .position(|a| *a == b)
        .expect("sebagian melimpah ke B");
    assert!(pertama_b >= 1, "request pertama tidak boleh langsung ke B");
    assert!(
        urutan_akun[..pertama_b].iter().all(|a| *a == g.upool_id)
            && urutan_akun[pertama_b..].iter().all(|a| *a == b),
        "A terisi sampai rate menolak, baru B: {urutan_akun:?}"
    );
    assert!(
        per_akun.0 >= 1 && per_akun.1 >= 1,
        "A dulu, sisanya ke B: {per_akun:?}"
    );
    let (di_a, di_b) = (per_akun.0 as i64, per_akun.1 as i64);
    assert_eq!(
        (antre(g.upool_id).await, antre(b).await),
        (di_a, di_b),
        "booking pindah ke akun dispatch"
    );
    // Rebuild dari PostgreSQL menulis counter yang sama (atribusi lewat upstream_pool_id).
    siapkan_redis(&db).await;
    assert_eq!((antre(g.upool_id).await, antre(b).await), (di_a, di_b));
}

/// Akun `terbuka` dilewati dan downstream pool tidak diblokir karena akun pertamanya menolak.
#[tokio::test]
#[ignore]
async fn akun_terbuka_dilewati_dan_downstream_pool_tidak_diblokir() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    let b = tambah_akun(&su, &g, &OpsiGraf::default()).await;
    let mut ids = Vec::new();
    for _ in 0..3 {
        ids.push(buat_request(&su, &g, &Req::queued()).await);
    }

    let kuota = siapkan_redis(&db).await;
    bukakan(&kuota, g.upool_id).await;
    let perekam = Perekam::default();
    let r = putar(
        &db,
        &kuota,
        &perekam,
        &JedaTetap(0),
        &konf_akun(&[g.upool_id, b]),
        Utc::now(),
    )
    .await
    .expect("putaran");

    assert_eq!(r.dikirim.len(), 3, "semua lewat B di putaran pertama");
    for id in &ids {
        assert_eq!(baca(&su, *id).await.upstream_pool_id, Some(b));
        assert!(!ada_slot(g.upool_id, *id, 1).await, "A tidak memberi token");
    }
    // Booking (rute pertama A) pindah ke B untuk ketiganya.
    assert_eq!((antre(g.upool_id).await, antre(b).await), (0, 3));
}

/// Semua akun istirahat: tidak ada yang terkirim, putaran berakhir cepat, dan lama tidur loop mengikuti pulih tercepat.
#[tokio::test]
#[ignore]
async fn semua_akun_istirahat_tidak_mengirim_dan_putaran_berakhir() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    let b = tambah_akun(&su, &g, &OpsiGraf::default()).await;
    let id = buat_request(&su, &g, &Req::queued()).await;
    buat_request(&su, &g, &Req::queued()).await;

    let kuota = siapkan_redis(&db).await;
    istirahatkan(&kuota, g.upool_id, 30).await;
    istirahatkan(&kuota, b, 3).await;
    let mulai = Instant::now();
    let r = putar(
        &db,
        &kuota,
        &Perekam::default(),
        &JedaTetap(0),
        &konf_akun(&[g.upool_id, b]),
        Utc::now(),
    )
    .await
    .expect("putaran");

    assert!(
        mulai.elapsed() < Duration::from_secs(2),
        "tidak berputar pada request yang tidak bisa dikirim"
    );
    assert!(r.dikirim.is_empty());
    assert_eq!(baca(&su, id).await.status, "queued");
    let tunggu = r.tunggu_mikro.expect("tunggu dari akun istirahat");
    assert!(
        (1..=3_000_000).contains(&tunggu),
        "pulih tercepat adalah B: {tunggu}"
    );
}

/// Anti-afinitas: retry yang percobaan sebelumnya di A dikirim ke B walau A punya kuota.
#[tokio::test]
#[ignore]
async fn retry_yang_sebelumnya_di_a_dikirim_ke_b_dan_booking_pindah() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    let b = tambah_akun(&su, &g, &OpsiGraf::default()).await;
    let retry = buat_request(
        &su,
        &g,
        &Req {
            attempt: 1,
            ..Req::queued()
        },
    )
    .await;

    let kuota = siapkan_redis(&db).await;
    assert_eq!(
        (antre(g.upool_id).await, antre(b).await),
        (1, 0),
        "retry menunggu di A"
    );
    let perekam = Perekam::default();
    let r = putar(
        &db,
        &kuota,
        &perekam,
        &JedaTetap(0),
        &konf_akun(&[g.upool_id, b]),
        Utc::now(),
    )
    .await
    .expect("putaran");

    assert_eq!(r.dikirim, vec![retry]);
    assert_eq!(baca(&su, retry).await.upstream_pool_id, Some(b));
    assert!(
        ada_slot(b, retry, 2).await,
        "token untuk percobaan kedua di B"
    );
    assert_eq!((antre(g.upool_id).await, antre(b).await), (0, 1));
}

/// Retry budget habis di semua akun: hanya request retry itu yang dilewati; request baru tetap dikirim.
#[tokio::test]
#[ignore]
async fn retry_budget_habis_di_semua_akun_melewati_hanya_request_retry() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let tanpa_budget = OpsiGraf {
        retry_rasio: "0.000",
        retry_min: 0,
        ..OpsiGraf::default()
    };
    let g = buat_graf(&su, &tanpa_budget).await;
    let b = tambah_akun(&su, &g, &tanpa_budget).await;
    let retry = buat_request(
        &su,
        &g,
        &Req {
            attempt: 1,
            ..Req::queued()
        },
    )
    .await;
    let baru = buat_request(&su, &g, &Req::queued()).await;

    let kuota = siapkan_redis(&db).await;
    let r = putar(
        &db,
        &kuota,
        &Perekam::default(),
        &JedaTetap(0),
        &konf_akun(&[g.upool_id, b]),
        Utc::now(),
    )
    .await
    .expect("putaran");

    assert_eq!(r.dikirim, vec![baru]);
    assert_eq!(r.dilewati_retry, 1);
    assert_eq!(baca(&su, retry).await.status, "queued");
}

/// Dua downstream pool berbagi akun A: urutan global `prioritas_efektif` tetap, lintas downstream pool.
#[tokio::test]
#[ignore]
async fn dua_downstream_pool_berbagi_akun_menjaga_prioritas_efektif_global() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let g1 = buat_graf(&su, &OpsiGraf::default()).await;
    let b = tambah_akun(&su, &g1, &OpsiGraf::default()).await;
    // Downstream pool kedua hanya punya akun A.
    let g2 = tambah_downstream_pool(&su, &g1).await;
    let mut rendah = Vec::new();
    for _ in 0..3 {
        let r = Req {
            prioritas: 2,
            ..Req::queued()
        };
        rendah.push(buat_request(&su, &g1, &r).await);
    }
    let mut tinggi = Vec::new();
    for _ in 0..3 {
        tinggi.push(buat_request(&su, &g2, &Req::queued()).await);
    }

    let kuota = siapkan_redis(&db).await;
    let perekam = Perekam::default();
    putar(
        &db,
        &kuota,
        &perekam,
        &JedaTetap(0),
        &konf_akun(&[g1.upool_id, b]),
        Utc::now(),
    )
    .await
    .expect("putaran");

    let terkirim = perekam.id();
    assert_eq!(terkirim.len(), 6);
    let himpunan = |ids: &[Uuid]| {
        ids.iter()
            .copied()
            .collect::<std::collections::HashSet<Uuid>>()
    };
    assert_eq!(
        himpunan(&terkirim[..3]),
        himpunan(&tinggi),
        "prioritas 1 dulu"
    );
    assert_eq!(himpunan(&terkirim[3..]), himpunan(&rendah));
    for id in &tinggi {
        assert_eq!(
            baca(&su, *id).await.upstream_pool_id,
            Some(g1.upool_id),
            "downstream pool kedua hanya punya A"
        );
    }
}

/// R-1 dan ADR-0014 D4 butir 5: kesehatan hanya dibaca skrip `_rute`. Akun A yang `terbuka` bagi downstream pool multi
/// rute tetap melayani downstream pool satu rute yang memakainya lewat skrip F0, dalam putaran yang sama.
#[tokio::test]
#[ignore]
async fn akun_terbuka_tetap_melayani_downstream_pool_satu_rute_yang_berbagi_akun() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let g1 = buat_graf(&su, &OpsiGraf::default()).await;
    let b = tambah_akun(&su, &g1, &OpsiGraf::default()).await;
    // Downstream pool kedua hanya punya A.
    let g2 = tambah_downstream_pool(&su, &g1).await;
    let multi = buat_request(&su, &g1, &Req::queued()).await;
    let tunggal = buat_request(
        &su,
        &g2,
        &Req {
            prioritas: 2,
            ..Req::queued()
        },
    )
    .await;

    let kuota = siapkan_redis(&db).await;
    bukakan(&kuota, g1.upool_id).await;
    let r = putar(
        &db,
        &kuota,
        &Perekam::default(),
        &JedaTetap(0),
        &konf_akun(&[g1.upool_id, b]),
        Utc::now(),
    )
    .await
    .expect("putaran");

    assert_eq!(
        r.dikirim,
        vec![multi, tunggal],
        "kedua downstream pool terlayani"
    );
    assert_eq!(
        baca(&su, multi).await.upstream_pool_id,
        Some(b),
        "multi rute menghindari A"
    );
    assert_eq!(
        baca(&su, tunggal).await.upstream_pool_id,
        Some(g1.upool_id),
        "satu rute memakai F0 dan tidak membaca kesehatan"
    );
}

/// Publisher yang mencatat counter `antre` kedua akun pada saat publish.
struct PublisherPengamat {
    a: Uuid,
    b: Uuid,
    lihat: Mutex<Vec<(i64, i64)>>,
}

impl JobPublisher for PublisherPengamat {
    async fn publish(&self, _queue: &str, _request_id: Uuid) -> Result<(), QueueError> {
        let a = antre(self.a).await;
        let b = antre(self.b).await;
        self.lihat.lock().unwrap().push((a, b));
        Ok(())
    }
}

/// Booking pindah sebelum publish: saat worker bisa mengklaim, `antre` B sudah memuat request ini dan A sudah
/// melepasnya, jadi klaim mengurangi counter yang benar.
#[tokio::test]
#[ignore]
async fn pemindahan_booking_terjadi_sebelum_publish() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let (g, b) = a_tanpa_kuota(&su).await;
    buat_request(
        &su,
        &g,
        &Req {
            antre_upstream_pool_id: Some(g.upool_id),
            ..Req::queued()
        },
    )
    .await;

    let kuota = siapkan_redis(&db).await;
    assert_eq!((antre(g.upool_id).await, antre(b).await), (1, 0));
    let pengamat = PublisherPengamat {
        a: g.upool_id,
        b,
        lihat: Mutex::new(Vec::new()),
    };
    let r = putar(
        &db,
        &kuota,
        &pengamat,
        &JedaTetap(0),
        &konf_akun(&[g.upool_id, b]),
        Utc::now(),
    )
    .await
    .expect("putaran");

    assert_eq!(r.dikirim.len(), 1);
    assert_eq!(*pengamat.lihat.lock().unwrap(), vec![(0, 1)]);
}

/// R-1: downstream pool satu rute tidak memindahkan booking dan tidak menyentuh counter `antre` saat dispatch (worker
/// yang menguranginya saat klaim).
#[tokio::test]
#[ignore]
async fn satu_rute_tidak_memindahkan_booking() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    let id = buat_request(
        &su,
        &g,
        &Req {
            antre_upstream_pool_id: Some(g.upool_id),
            ..Req::queued()
        },
    )
    .await;

    let kuota = siapkan_redis(&db).await;
    assert_eq!(antre(g.upool_id).await, 1);
    let r = putar(
        &db,
        &kuota,
        &Perekam::default(),
        &JedaTetap(0),
        &konf(g.upool_id),
        Utc::now(),
    )
    .await
    .expect("putaran");
    assert_eq!(r.dikirim, vec![id]);
    assert_eq!(
        antre(g.upool_id).await,
        1,
        "dispatcher tidak mengubah antre"
    );
}

/// Akun A diblokir di tengah putaran (rate habis): sisa request prioritas 1 milik downstream pool yang hanya punya A
/// menunggu, sedangkan downstream pool multi rute yang berbagi A tetap jalan lewat B di putaran yang sama.
#[tokio::test]
#[ignore]
async fn a_diblokir_di_tengah_putaran_pool_satu_rute_menunggu_dan_pool_multi_rute_lanjut_lewat_b() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let g1 = buat_graf(
        &su,
        &OpsiGraf {
            parameter: serde_json::json!({
                "rate": { "tps": { "t_mikro": 1_000_000, "burst": 2 } },
                "maks_konkurensi": 5_000,
                "timeout_total_upstream_detik": 30
            }),
            ..OpsiGraf::default()
        },
    )
    .await;
    let b = tambah_akun(&su, &g1, &OpsiGraf::default()).await;
    // Downstream pool kedua hanya punya A, dengan prioritas 1 (didahulukan).
    let g2 = tambah_downstream_pool(&su, &g1).await;
    let mut tunggal = Vec::new();
    for _ in 0..6 {
        tunggal.push(buat_request(&su, &g2, &Req::queued()).await);
    }
    let mut multi = Vec::new();
    for _ in 0..3 {
        multi.push(
            buat_request(
                &su,
                &g1,
                &Req {
                    prioritas: 2,
                    ..Req::queued()
                },
            )
            .await,
        );
    }

    let kuota = siapkan_redis(&db).await;
    let r = putar(
        &db,
        &kuota,
        &Perekam::default(),
        &JedaTetap(0),
        &konf_akun(&[g1.upool_id, b]),
        Utc::now(),
    )
    .await
    .expect("putaran");

    let mut dikirim_tunggal = 0;
    for id in &tunggal {
        let x = baca(&su, *id).await;
        match x.status.as_str() {
            "dispatched" => {
                dikirim_tunggal += 1;
                assert_eq!(x.upstream_pool_id, Some(g1.upool_id), "hanya punya A");
            }
            "queued" => assert_eq!(
                x.upstream_pool_id, None,
                "yang menunggu tidak dipaku ke akun"
            ),
            lain => panic!("status {lain}"),
        }
    }
    assert!(
        (1..6).contains(&dikirim_tunggal),
        "A menerima sampai rate menolak, sisanya menunggu: {dikirim_tunggal}"
    );
    for id in &multi {
        let x = baca(&su, *id).await;
        assert_eq!(
            (x.status.as_str(), x.upstream_pool_id),
            ("dispatched", Some(b)),
            "downstream pool multi rute lanjut lewat B"
        );
    }
    assert_eq!(r.dikirim.len(), dikirim_tunggal + 3);
}

/// Publisher yang mengaktifkan satu rute di tengah putaran, saat publish pertama.
struct PublisherAktifkanRute {
    su: PgPool,
    dpool: Uuid,
    sudah: std::sync::atomic::AtomicBool,
}

impl JobPublisher for PublisherAktifkanRute {
    async fn publish(&self, _queue: &str, _request_id: Uuid) -> Result<(), QueueError> {
        if !self.sudah.swap(true, std::sync::atomic::Ordering::SeqCst) {
            sqlx::query(
                "UPDATE downstream_pool_rute SET aktif = true WHERE downstream_pool_id = $1",
            )
            .bind(self.dpool)
            .execute(&self.su)
            .await
            .expect("aktifkan rute");
        }
        Ok(())
    }
}

/// Rute downstream pool C aktif sesudah rute dibaca putaran ini: C tidak ada di peta rute, tetapi kueri kandidat sudah
/// melihatnya. Request teratas C dilewati tanpa membuat putaran berputar padanya sampai batas waktu, jadi downstream pool
/// lain yang lebih rendah prioritasnya tetap dilayani; C dilihat putaran berikutnya.
#[tokio::test]
#[ignore]
async fn downstream_pool_yang_rutenya_aktif_di_tengah_putaran_tidak_membuat_pool_lain_kelaparan() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let g1 = buat_graf(&su, &OpsiGraf::default()).await;
    let c = tambah_downstream_pool(&su, &g1).await;
    let d = tambah_downstream_pool(&su, &g1).await;
    sqlx::query("UPDATE downstream_pool_rute SET aktif = false WHERE downstream_pool_id = $1")
        .bind(c.dpool_id)
        .execute(&su)
        .await
        .expect("matikan rute C");
    let r1 = buat_request(&su, &g1, &Req::queued()).await;
    let rc = buat_request(&su, &c, &Req::queued()).await;
    let rd = buat_request(
        &su,
        &d,
        &Req {
            prioritas: 3,
            ..Req::queued()
        },
    )
    .await;

    let kuota = siapkan_redis(&db).await;
    let publisher = PublisherAktifkanRute {
        su: su.clone(),
        dpool: c.dpool_id,
        sudah: std::sync::atomic::AtomicBool::new(false),
    };
    let mut k = konf(g1.upool_id);
    k.batas_waktu = Duration::from_secs(2);
    let r = putar(&db, &kuota, &publisher, &JedaTetap(0), &k, Utc::now())
        .await
        .expect("putaran");

    // Tanpa penggabungan `diblokir_dp_lain`, C terpilih, dilewati, dan terpilih lagi sampai batas waktu: D tidak pernah
    // dilayani. Bukti bahwa putaran tidak berputar pada C adalah D terkirim; tidak ada asersi waktu (tidak stabil).
    assert_eq!(r.dikirim, vec![r1, rd], "D dilayani walau C teratas");
    assert_eq!(
        baca(&su, rc).await.status,
        "queued",
        "C menunggu putaran berikutnya"
    );
}

/// Request async yang gagal di A karena penolakan akun (401: A `terbuka`, kembali `queued` dengan percobaan 1) tidak
/// tersangkut walau hanya sebagian akun yang sehat: B istirahat, C sehat, jadi percobaan kedua dikirim lewat C di putaran
/// pertama, dan booking pindah dari A ke C.
#[tokio::test]
#[ignore]
async fn retry_sesudah_penolakan_akun_tidak_tersangkut_dan_dikirim_lewat_satu_satunya_akun_sehat() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    let b = tambah_akun(&su, &g, &OpsiGraf::default()).await;
    let c = tambah_akun(&su, &g, &OpsiGraf::default()).await;
    let retry = buat_request(
        &su,
        &g,
        &Req {
            attempt: 1,
            ..Req::queued()
        },
    )
    .await;

    let kuota = siapkan_redis(&db).await;
    bukakan(&kuota, g.upool_id).await;
    istirahatkan(&kuota, b, 30).await;
    let r = putar(
        &db,
        &kuota,
        &Perekam::default(),
        &JedaTetap(0),
        &konf_akun(&[g.upool_id, b, c]),
        Utc::now(),
    )
    .await
    .expect("putaran");

    assert_eq!(r.dikirim, vec![retry]);
    assert_eq!(baca(&su, retry).await.upstream_pool_id, Some(c));
    assert!(ada_slot(c, retry, 2).await, "token percobaan kedua di C");
    assert!(!ada_slot(g.upool_id, retry, 2).await && !ada_slot(b, retry, 2).await);
    assert_eq!(
        (antre(g.upool_id).await, antre(b).await, antre(c).await),
        (0, 0, 1),
        "booking pindah dari A ke C"
    );
}

/// ADR-0014 D14 + Review Focus 5: request yang dipindah K-20 (percobaan terakhir di A, A dinonaktifkan, B aktif) dikirim
/// lewat B di putaran pertama, tidak lewat A. Counter `antre` mengikuti akun dispatch, dan rebuild dari PostgreSQL menulis
/// angka yang sama dengan counter hidup.
#[tokio::test]
#[ignore]
async fn request_yang_dipindah_k20_dikirim_lewat_b_dan_antre_sama_dengan_rebuild() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    let b = tambah_akun(&su, &g, &OpsiGraf::default()).await;
    let pindah = buat_request(
        &su,
        &g,
        &Req {
            attempt: 1,
            ..Req::queued()
        },
    )
    .await;
    sqlx::query("UPDATE upstream_pool SET aktif = false WHERE upstream_pool_id = $1")
        .bind(g.upool_id)
        .execute(&su)
        .await
        .expect("nonaktifkan A");

    let kuota = siapkan_redis(&db).await;
    let perekam = Perekam::default();
    let r = putar(
        &db,
        &kuota,
        &perekam,
        &JedaTetap(0),
        &konf_akun(&[g.upool_id, b]),
        Utc::now(),
    )
    .await
    .expect("putaran");

    assert_eq!(r.dikirim, vec![pindah]);
    let x = baca(&su, pindah).await;
    assert_eq!(
        (x.status.as_str(), x.upstream_pool_id),
        ("dispatched", Some(b))
    );
    assert_eq!(perekam.0.lock().unwrap()[0].0, nama_antrean_upstream(b));
    assert!(ada_slot(b, pindah, 2).await && !ada_slot(g.upool_id, pindah, 2).await);
    let hidup = (antre(g.upool_id).await, antre(b).await);
    assert_eq!(hidup, (0, 1), "booking ada di akun dispatch");
    siapkan_redis(&db).await;
    assert_eq!(
        (antre(g.upool_id).await, antre(b).await),
        hidup,
        "rebuild sama dengan counter hidup"
    );
}

/// ADR-0014 D10: `poolrouter_rute_pilih_total` menghitung setiap token yang diberikan di jalur multi rute. Akun pertama yang
/// diminta tokennya adalah `utama`, yang menerima sesudah akun sebelumnya menolak adalah `limpahan`. Downstream pool satu
/// rute memakai skrip F0 dan tidak menghitung apa pun.
#[tokio::test]
#[ignore]
async fn dispatcher_menghitung_rute_pilih_utama_dan_limpahan_hanya_untuk_multi_rute() {
    let handle = handle_metrik();
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(
        &su,
        &OpsiGraf {
            parameter: serde_json::json!({
                "rate": { "tps": { "t_mikro": 1_000_000, "burst": 2 } },
                "maks_konkurensi": 5_000,
                "timeout_total_upstream_detik": 30
            }),
            ..OpsiGraf::default()
        },
    )
    .await;
    let b = tambah_akun(&su, &g, &OpsiGraf::default()).await;
    let satu = buat_graf(&su, &OpsiGraf::default()).await;
    for _ in 0..5 {
        buat_request(&su, &g, &Req::queued()).await;
    }
    buat_request(&su, &satu, &Req::queued()).await;

    let kuota = siapkan_redis(&db).await;
    let perekam = Perekam::default();
    let r = putar(
        &db,
        &kuota,
        &perekam,
        &JedaTetap(0),
        &konf_akun(&[g.upool_id, b, satu.upool_id]),
        Utc::now(),
    )
    .await
    .expect("putaran");
    assert_eq!(r.dikirim.len(), 6);

    let seri = |dp: Uuid, akun: Uuid, peran: &str| {
        format!(
            r#"poolrouter_rute_pilih_total{{downstream_pool_id="{dp}",upstream_pool_id="{akun}",peran="{peran}"}}"#
        )
    };
    let teks = handle.render();
    let nilai = |s: &str| -> f64 {
        teks.lines()
            .find_map(|l| l.strip_prefix(s).and_then(|r| r.strip_prefix(' ')))
            .map_or(0.0, |v| v.parse().unwrap())
    };
    let di_a = nilai(&seri(g.dpool_id, g.upool_id, "utama"));
    let di_b = nilai(&seri(g.dpool_id, b, "limpahan"));
    assert!(
        di_a >= 1.0 && di_b >= 1.0,
        "A dulu, sisanya limpahan ke B:\n{teks}"
    );
    assert_eq!(di_a + di_b, 5.0, "satu hitungan per token yang diberikan");
    assert_eq!(nilai(&seri(g.dpool_id, g.upool_id, "limpahan")), 0.0);
    assert_eq!(nilai(&seri(g.dpool_id, b, "utama")), 0.0);
    assert!(
        !teks.contains(&format!(r#"downstream_pool_id="{}""#, satu.dpool_id)),
        "satu rute tidak menghitung rute_pilih:\n{teks}"
    );
}
