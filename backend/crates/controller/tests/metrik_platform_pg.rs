//! Job `metrik_platform` terhadap PostgreSQL nyata (BE-1, ADR-0001 5a.9, ADR-0006
//! bagian 7 dan 11). Dijalankan `make -C backend uji-pg`; `#[ignore]` karena
//! butuh `POOLROUTER_TEST_DATABASE_URL_*`.
//!
//! Kode yang diuji berjalan sebagai `pr_controller`, jadi grant (konfigurasi_platform,
//! `kedaluwarsa_at`, `fn_admin_mfa_aktif`) ikut teruji. Fixture ditulis superuser.
//! Gauge dibaca dari recorder global proses (`runtime::handle_metrik`, sama dengan
//! `/metrics`); setiap uji memakai UUID miliknya sendiri, jadi gauge uji lain tidak
//! mengganggu. Database dipakai bersama uji lain: jumlah admin dibandingkan sebagai
//! selisih, dan ambang dikembalikan di akhir.

mod umum;

use chrono::{DateTime, Duration, Utc};
use poolrouter_controller::dlq::{DlqMetrik, UkurDlq};
use poolrouter_controller::jadwal::{HasilSiklus, KotakFutur, Pekerjaan, satu_siklus};
use poolrouter_controller::leader::Leader;
use poolrouter_controller::metrik_platform::{MetrikPlatform, kumpulkan};
use poolrouter_core::kuota::store::KuotaStore;
use poolrouter_core::runtime::handle_metrik;
use poolrouter_core::rute::sehat::{HasilSehat, KonfigurasiSehat};
use sqlx::PgPool;
use std::sync::Arc;
use umum::*;
use uuid::Uuid;

/// Nilai satu seri dari teks `/metrics`: baris yang diawali `seri` lalu spasi.
fn nilai(teks: &str, seri: &str) -> Option<String> {
    teks.lines()
        .find_map(|b| b.strip_prefix(seri).and_then(|r| r.strip_prefix(' ')))
        .map(str::to_owned)
}

fn angka(teks: &str, seri: &str) -> f64 {
    nilai(teks, seri)
        .unwrap_or_else(|| panic!("seri {seri} tidak ada di:\n{teks}"))
        .parse()
        .unwrap()
}

fn kedalaman(pool: Uuid, status: &str) -> String {
    format!(r#"poolrouter_antrean_kedalaman{{upstream_pool_id="{pool}",status="{status}"}}"#)
}

async fn jalankan_job(db: &PgPool, sekarang: DateTime<Utc>) {
    MetrikPlatform::baru(db.clone())
        .jalankan(sekarang)
        .await
        .expect("job metrik_platform");
}

struct LeaderSaklar(bool);

impl Leader for LeaderSaklar {
    fn masih_leader(&self) -> KotakFutur<'_, bool> {
        let nilai = self.0;
        Box::pin(async move { nilai })
    }
}

#[tokio::test]
#[ignore]
async fn antrean_kedalaman_dan_umur_mengikuti_baris_request() {
    let _ = handle_metrik();
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    let kosong = buat_graf(&su, &OpsiGraf::default()).await;

    // Dua queued yang belum pernah di-dispatch (upstream_pool_id NULL, pool diturunkan
    // dari rute pertama), satu dispatched, satu in_flight, satu done (tidak dihitung).
    for _ in 0..2 {
        buat_request(&su, &g, &Req::queued()).await;
    }
    buat_request(
        &su,
        &g,
        &Req {
            status: "dispatched",
            ..Req::queued()
        },
    )
    .await;
    buat_request(
        &su,
        &g,
        &Req {
            status: "in_flight",
            attempt: 1,
            ..Req::queued()
        },
    )
    .await;
    buat_request(
        &su,
        &g,
        &Req {
            status: "done",
            attempt: 1,
            ..Req::queued()
        },
    )
    .await;
    let tertua: DateTime<Utc> = sqlx::query_scalar(
        "SELECT min(received_at) FROM request
          WHERE client_id = $1 AND status IN ('queued', 'dispatched')",
    )
    .bind(g.client_id)
    .fetch_one(&su)
    .await
    .unwrap();

    let sekarang = Utc::now() + Duration::minutes(10);
    jalankan_job(&db, sekarang).await;
    let teks = handle_metrik().render();

    assert_eq!(angka(&teks, &kedalaman(g.upool_id, "queued")), 2.0);
    assert_eq!(angka(&teks, &kedalaman(g.upool_id, "dispatched")), 1.0);
    assert_eq!(angka(&teks, &kedalaman(g.upool_id, "in_flight")), 1.0);
    let umur = angka(
        &teks,
        &format!(
            r#"poolrouter_antrean_umur_tertua_seconds{{upstream_pool_id="{}"}}"#,
            g.upool_id
        ),
    );
    let harap = (sekarang - tertua).num_milliseconds() as f64 / 1000.0;
    assert!(
        (umur - harap).abs() < 0.01,
        "umur {umur} harus ~{harap} detik"
    );

    // Pool tanpa request: nol eksplisit, bukan seri yang hilang.
    for status in ["queued", "dispatched", "in_flight"] {
        assert_eq!(angka(&teks, &kedalaman(kosong.upool_id, status)), 0.0);
    }
    assert_eq!(
        angka(
            &teks,
            &format!(
                r#"poolrouter_antrean_umur_tertua_seconds{{upstream_pool_id="{}"}}"#,
                kosong.upool_id
            )
        ),
        0.0
    );
}

#[tokio::test]
#[ignore]
async fn antrean_yang_dikosongkan_kembali_ke_nol_di_siklus_berikutnya() {
    let _ = handle_metrik();
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    let id = buat_request(&su, &g, &Req::queued()).await;

    jalankan_job(&db, Utc::now()).await;
    assert_eq!(
        angka(&handle_metrik().render(), &kedalaman(g.upool_id, "queued")),
        1.0
    );

    // Batal oleh client: status, baris history (T-04) dan status webhook dalam satu transaksi.
    let mut tx = su.begin().await.unwrap();
    sqlx::query("UPDATE request SET status = 'cancelled', cancel_reason = 'dibatalkan_client', cancelled_by = 'client', completed_at = now(), webhook_status = 'tidak_dikirim' WHERE request_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, alasan, aktor)
         SELECT $1, coalesce(max(seq), 0) + 1, 'queued', 'cancelled', 'dibatalkan_client', 'client'
           FROM request_status_history WHERE request_id = $1",
    )
    .bind(id)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    jalankan_job(&db, Utc::now()).await;
    assert_eq!(
        angka(&handle_metrik().render(), &kedalaman(g.upool_id, "queued")),
        0.0,
        "seri lama harus ditimpa nol, bukan tertinggal di 1"
    );
}

#[tokio::test]
#[ignore]
async fn kredensial_sisa_hari_memakai_kedaluwarsa_aktif_paling_awal() {
    let _ = handle_metrik();
    let su = pool_su().await;
    let db = pool_controller().await;
    let sekarang = Utc::now();

    // Client A: dua kredensial aktif (10 dan 40 hari) dan satu yang dicabut (2 hari, diabaikan).
    let a = buat_graf(&su, &OpsiGraf::default()).await;
    sqlx::query("UPDATE client_kredensial SET kedaluwarsa_at = $2 WHERE credential_id = $1")
        .bind(a.kredensial_id)
        .bind(sekarang + Duration::days(40))
        .execute(&su)
        .await
        .unwrap();
    // Urutan menjaga batas dua kredensial aktif per client: yang 2 hari dicabut sebelum yang 10 hari dibuat.
    for (hari, dicabut) in [(2, true), (10, false)] {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO client_kredensial (credential_id, client_id, jenis, kunci_hash, dibuat_oleh, kedaluwarsa_at)
             VALUES ($1, $2, 'api_key', $3, $4, $5)",
        )
        .bind(id)
        .bind(a.client_id)
        .bind(vec![9u8; 32])
        .bind(a.admin_id)
        .bind(sekarang + Duration::days(hari))
        .execute(&su)
        .await
        .unwrap();
        if dicabut {
            sqlx::query("UPDATE client_kredensial SET status = 'dicabut', dicabut_at = now(), dicabut_oleh = $2 WHERE credential_id = $1")
                .bind(id)
                .bind(a.admin_id)
                .execute(&su)
                .await
                .unwrap();
        }
    }
    // Client B: kredensial aktif tanpa kedaluwarsa. Client C: nonaktif walau kredensialnya berlaku.
    let b = buat_graf(&su, &OpsiGraf::default()).await;
    let c = buat_graf(&su, &OpsiGraf::default()).await;
    sqlx::query("UPDATE client_kredensial SET kedaluwarsa_at = $2 WHERE credential_id = $1")
        .bind(c.kredensial_id)
        .bind(sekarang + Duration::days(5))
        .execute(&su)
        .await
        .unwrap();
    sqlx::query("UPDATE client SET aktif = false WHERE client_id = $1")
        .bind(c.client_id)
        .execute(&su)
        .await
        .unwrap();

    jalankan_job(&db, sekarang).await;
    let teks = handle_metrik().render();
    let seri = |id: Uuid| format!(r#"poolrouter_kredensial_sisa_hari{{client_id="{id}"}}"#);
    let sisa_a = angka(&teks, &seri(a.client_id));
    assert!((sisa_a - 10.0).abs() < 0.001, "A: {sisa_a}");
    assert_eq!(nilai(&teks, &seri(b.client_id)).as_deref(), Some("NaN"));
    assert_eq!(nilai(&teks, &seri(c.client_id)).as_deref(), Some("NaN"));
}

#[tokio::test]
#[ignore]
async fn admin_mfa_aktif_menghitung_platform_admin_aktif_dengan_totp_terkonfirmasi() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let sebelum = kumpulkan(&db, Utc::now(), false)
        .await
        .unwrap()
        .admin_mfa_aktif;

    async fn admin(su: &PgPool, id: Uuid, aktif: bool, peran: &str, mfa: &str) {
        sqlx::query(
            "INSERT INTO admin_user (pengguna_id, username, password_hash, aktif) VALUES ($1, $2, 'x', $3)",
        )
        .bind(id)
        .bind(format!("mfa-{}", id.simple()))
        .bind(aktif)
        .execute(su)
        .await
        .unwrap();
        match peran {
            "tanpa_peran" => {}
            "dicabut" | "kedaluwarsa" | "aktif" => {
                sqlx::query(
                    "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, berlaku_sampai, dicabut_at)
                     VALUES ($1, 'platform_admin', $1,
                             CASE WHEN $2 = 'kedaluwarsa' THEN now() - interval '1 day' END,
                             CASE WHEN $2 = 'dicabut' THEN now() END)",
                )
                .bind(id)
                .bind(peran)
                .execute(su)
                .await
                .unwrap();
            }
            _ => unreachable!(),
        }
        if mfa != "tanpa" {
            sqlx::query(
                "INSERT INTO pengguna_mfa (pengguna_id, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, status, dikonfirmasi_at)
                 VALUES ($1, '\\xaa', '\\xbb', '\\xcc', 'kek-uji', $2, CASE WHEN $2 = 'aktif' THEN now() END)",
            )
            .bind(id)
            .bind(mfa)
            .execute(su)
            .await
            .unwrap();
        }
    }
    // Hanya yang pertama dihitung.
    admin(&su, Uuid::now_v7(), true, "aktif", "aktif").await;
    admin(&su, Uuid::now_v7(), true, "aktif", "menunggu_konfirmasi").await;
    admin(&su, Uuid::now_v7(), true, "aktif", "tanpa").await;
    admin(&su, Uuid::now_v7(), true, "dicabut", "aktif").await;
    admin(&su, Uuid::now_v7(), true, "kedaluwarsa", "aktif").await;
    admin(&su, Uuid::now_v7(), false, "aktif", "aktif").await;
    admin(&su, Uuid::now_v7(), true, "tanpa_peran", "aktif").await;

    let sesudah = kumpulkan(&db, Utc::now(), false)
        .await
        .unwrap()
        .admin_mfa_aktif;
    assert_eq!(sesudah, sebelum + 1);
}

#[tokio::test]
#[ignore]
async fn auditor_aktif_menghitung_hibah_yang_berlaku_dan_yang_tanpa_batas_hanya_di_poc() {
    let su = pool_su().await;
    let db = pool_controller().await;
    let sebelum = kumpulkan(&db, Utc::now(), true).await.unwrap();
    let tanpa_batas_sebelum = sebelum.auditor_tanpa_batas.expect("poc: dihitung");

    async fn auditor(su: &PgPool, aktif: bool, keadaan: &str) {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO admin_user (pengguna_id, username, password_hash, aktif) VALUES ($1, $2, 'x', $3)",
        )
        .bind(id)
        .bind(format!("aud-{}", id.simple()))
        .bind(aktif)
        .execute(su)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, berlaku_sampai, dicabut_at)
             VALUES ($1, 'auditor', $1,
                     CASE $2 WHEN 'terbatas' THEN now() + interval '30 days' WHEN 'kedaluwarsa' THEN now() - interval '1 day' END,
                     CASE WHEN $2 = 'dicabut' THEN now() END)",
        )
        .bind(id)
        .bind(keadaan)
        .execute(su)
        .await
        .unwrap();
    }
    // Counted: one with an expiry, one without. Not counted: revoked, expired, user switched off.
    auditor(&su, true, "terbatas").await;
    auditor(&su, true, "tanpa_batas").await;
    auditor(&su, true, "dicabut").await;
    auditor(&su, true, "kedaluwarsa").await;
    auditor(&su, false, "terbatas").await;

    let sesudah = kumpulkan(&db, Utc::now(), true).await.unwrap();
    assert_eq!(sesudah.auditor_aktif, sebelum.auditor_aktif + 2);
    assert_eq!(sesudah.auditor_tanpa_batas, Some(tanpa_batas_sebelum + 1));
    // Outside poc the "no expiry" count is not published as a number: it is not a violation there.
    let luar_poc = kumpulkan(&db, Utc::now(), false).await.unwrap();
    assert_eq!(luar_poc.auditor_aktif, sesudah.auditor_aktif);
    assert_eq!(luar_poc.auditor_tanpa_batas, None);

    // and the gauges reach /metrics through the job
    MetrikPlatform::baru(db.clone())
        .dengan_auditor_batas_wajib(true)
        .jalankan(Utc::now())
        .await
        .expect("job");
    let teks = handle_metrik().render();
    assert_eq!(
        angka(&teks, "poolrouter_admin_auditor_aktif"),
        f64::from(u32::try_from(sesudah.auditor_aktif).unwrap())
    );
    assert!(angka(&teks, "poolrouter_admin_auditor_tanpa_batas") >= 1.0);
}

#[tokio::test]
#[ignore]
async fn ambang_alert_mengikuti_konfigurasi_platform() {
    let _ = handle_metrik();
    let su = pool_su().await;
    let db = pool_controller().await;

    jalankan_job(&db, Utc::now()).await;
    let teks = handle_metrik().render();
    for (nama, harap) in [
        ("kuota_peringatan", 0.8),
        ("kuota_kritis", 0.95),
        ("dlq_pesan", 0.0),
        ("kredensial_sisa_hari", 30.0),
        ("admin_mfa_aktif_min", 2.0),
    ] {
        assert_eq!(
            angka(
                &teks,
                &format!(r#"poolrouter_ambang_alert{{nama="{nama}"}}"#)
            ),
            harap,
            "{nama}"
        );
    }

    sqlx::query("UPDATE konfigurasi_platform SET nilai = '0.7'::jsonb WHERE kunci = 'ambang_alert.kuota_peringatan'")
        .execute(&su)
        .await
        .unwrap();
    jalankan_job(&db, Utc::now()).await;
    let ubah = angka(
        &handle_metrik().render(),
        r#"poolrouter_ambang_alert{nama="kuota_peringatan"}"#,
    );
    sqlx::query("UPDATE konfigurasi_platform SET nilai = '0.80'::jsonb WHERE kunci = 'ambang_alert.kuota_peringatan'")
        .execute(&su)
        .await
        .unwrap();
    assert_eq!(ubah, 0.7);
}

#[tokio::test]
#[ignore]
async fn hanya_leader_menjalankan_job_metrik_platform() {
    let _ = handle_metrik();
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    buat_request(&su, &g, &Req::queued()).await;
    let job = MetrikPlatform::baru(db);
    let seri = kedalaman(g.upool_id, "queued");

    let (hasil, galat) = satu_siklus(&LeaderSaklar(false), &[&job], Utc::now()).await;
    assert_eq!(hasil, HasilSiklus::BukanLeader);
    assert!(galat.is_empty());
    assert_eq!(
        nilai(&handle_metrik().render(), &seri),
        None,
        "standby tidak mengisi gauge"
    );

    let (hasil, galat) = satu_siklus(&LeaderSaklar(true), &[&job], Utc::now()).await;
    assert_eq!(hasil, HasilSiklus::Jalan);
    assert!(galat.is_empty(), "{galat:?}");
    assert_eq!(angka(&handle_metrik().render(), &seri), 1.0);
}

/// DLQ reader that reports an empty queue everywhere.
struct DlqKosong;

impl UkurDlq for DlqKosong {
    fn jumlah_dlq(&self, _antrean: &str) -> KotakFutur<'_, Result<u32, String>> {
        Box::pin(async { Ok(0) })
    }
}

/// A process that lost the lock reports `poolrouter_controller_leader` 0 and
/// overwrites the job gauges with NaN, so Prometheus (which joins job gauges to
/// `leader == 1`) and anyone reading `/metrics` directly never see a deposed
/// leader's last numbers as current. Regaining the lock restores both.
#[tokio::test]
#[ignore]
async fn kehilangan_lock_mengisi_leader_nol_dan_menimpa_gauge_job_dengan_nan() {
    let _ = handle_metrik();
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    buat_request(&su, &g, &Req::queued()).await;
    // A credential with an expiry, so the days-left gauge is a number (not NaN) while leader.
    sqlx::query("UPDATE client_kredensial SET kedaluwarsa_at = now() + interval '20 days' WHERE credential_id = $1")
        .bind(g.kredensial_id)
        .execute(&su)
        .await
        .unwrap();
    let metrik = MetrikPlatform::baru(db.clone());
    let dlq = DlqMetrik::baru(db, Arc::new(DlqKosong));
    let kedalaman_queued = kedalaman(g.upool_id, "queued");
    let umur = format!(
        r#"poolrouter_antrean_umur_tertua_seconds{{upstream_pool_id="{}"}}"#,
        g.upool_id
    );
    let sisa_hari = format!(
        r#"poolrouter_kredensial_sisa_hari{{client_id="{}"}}"#,
        g.client_id
    );
    let ambang_dlq = r#"poolrouter_ambang_alert{nama="dlq_pesan"}"#;
    let semua_job: [&str; 7] = [
        &kedalaman_queued,
        &umur,
        &sisa_hari,
        ambang_dlq,
        "poolrouter_admin_mfa_aktif",
        "poolrouter_admin_auditor_aktif",
        "poolrouter_dlq_pesan",
    ];

    let (hasil, galat) = satu_siklus(&LeaderSaklar(true), &[&metrik, &dlq], Utc::now()).await;
    assert_eq!(hasil, HasilSiklus::Jalan);
    assert!(galat.is_empty(), "{galat:?}");
    let teks = handle_metrik().render();
    assert_eq!(angka(&teks, "poolrouter_controller_leader"), 1.0);
    assert_eq!(angka(&teks, &kedalaman_queued), 1.0);
    for seri in semua_job {
        assert!(
            angka(&teks, seri).is_finite(),
            "{seri} harus berupa angka selama jadi leader"
        );
    }

    let (hasil, galat) = satu_siklus(&LeaderSaklar(false), &[&metrik, &dlq], Utc::now()).await;
    assert_eq!(hasil, HasilSiklus::BukanLeader);
    assert!(galat.is_empty());
    let teks = handle_metrik().render();
    assert_eq!(angka(&teks, "poolrouter_controller_leader"), 0.0);
    for seri in semua_job {
        assert_eq!(
            nilai(&teks, seri).as_deref(),
            Some("NaN"),
            "{seri} harus NaN setelah kehilangan lock"
        );
    }

    // A second cycle without the lock changes nothing and does not panic.
    let (hasil, _) = satu_siklus(&LeaderSaklar(false), &[&metrik, &dlq], Utc::now()).await;
    assert_eq!(hasil, HasilSiklus::BukanLeader);

    // Re-elected: the job publishes real numbers again.
    let (hasil, galat) = satu_siklus(&LeaderSaklar(true), &[&metrik, &dlq], Utc::now()).await;
    assert_eq!(hasil, HasilSiklus::Jalan);
    assert!(galat.is_empty(), "{galat:?}");
    let teks = handle_metrik().render();
    assert_eq!(angka(&teks, "poolrouter_controller_leader"), 1.0);
    assert_eq!(angka(&teks, &kedalaman_queued), 1.0);
}

#[tokio::test]
#[ignore]
async fn label_metrik_tidak_membawa_nik() {
    let _ = handle_metrik();
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    let nik = "0099887766554433";
    buat_request(
        &su,
        &g,
        &Req {
            nik: Some(nik.to_owned()),
            ..Req::queued()
        },
    )
    .await;
    jalankan_job(&db, Utc::now()).await;
    let teks = handle_metrik().render();
    assert!(!teks.contains(nik), "NIK bocor ke /metrics");
    assert!(teks.contains("poolrouter_antrean_kedalaman"));
}

/// ADR-0014 D7 butir 4: kedalaman antrean diatribusikan ke akun yang dibooking intake async.
#[tokio::test]
#[ignore]
async fn kedalaman_antrean_mengikuti_akun_yang_dibooking() {
    let _ = handle_metrik();
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    let b = tambah_akun(&su, &g, &OpsiGraf::default()).await;

    for _ in 0..2 {
        let r = Req {
            antre_upstream_pool_id: Some(b),
            ..Req::queued()
        };
        buat_request(&su, &g, &r).await;
    }
    // Tanpa booking: rute pertama (A).
    buat_request(&su, &g, &Req::queued()).await;

    jalankan_job(&db, Utc::now()).await;
    let teks = handle_metrik().render();
    assert_eq!(angka(&teks, &kedalaman(g.upool_id, "queued")), 1.0);
    assert_eq!(angka(&teks, &kedalaman(b, "queued")), 2.0);
}

// ---------------------------------------------------------------------------
// ADR-0014 D10: kesehatan akun dan ketersediaan rute. Kesehatan ditulis lewat `sehat_catat.lua` yang sama dengan produksi.
// ---------------------------------------------------------------------------

async fn buka_akun(kuota: &Kuota, akun: Uuid) {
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

fn tersedia(dp: Uuid) -> String {
    format!(r#"poolrouter_rute_akun_tersedia{{downstream_pool_id="{dp}"}}"#)
}

fn keadaan(akun: Uuid, k: &str) -> String {
    format!(r#"poolrouter_akun_keadaan{{upstream_pool_id="{akun}",keadaan="{k}"}}"#)
}

async fn job_dengan_redis(db: &PgPool) {
    MetrikPlatform::baru(db.clone())
        .dengan_redis(klien_redis())
        .jalankan(Utc::now())
        .await
        .expect("job metrik_platform");
}

/// Dua akun yang sama-sama `terbuka` mengekspor `poolrouter_rute_akun_tersedia 0`; satu akun pulih membuatnya 1; mematikan
/// sakelar satu rute meninggalkan satu rute aktif, dan downstream pool itu tidak melaporkan apa pun (NaN): jalur satu rute
/// tidak pernah membaca kesehatan.
#[tokio::test]
#[ignore]
async fn rute_akun_tersedia_nol_saat_semua_akun_terbuka_dan_nan_di_bawah_dua_rute_aktif() {
    let _ = handle_metrik();
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    let b = tambah_akun(&su, &g, &OpsiGraf::default()).await;
    let kuota = siapkan_redis(&db).await;
    buka_akun(&kuota, g.upool_id).await;
    buka_akun(&kuota, b).await;

    job_dengan_redis(&db).await;
    let teks = handle_metrik().render();
    assert_eq!(nilai(&teks, &tersedia(g.dpool_id)).as_deref(), Some("0"));
    assert_eq!(
        nilai(&teks, &keadaan(g.upool_id, "terbuka")).as_deref(),
        Some("1")
    );
    assert_eq!(
        nilai(&teks, &keadaan(g.upool_id, "tertutup")).as_deref(),
        Some("0")
    );
    assert_eq!(nilai(&teks, &keadaan(b, "terbuka")).as_deref(), Some("1"));

    // B pulih (kunci hilang = tertutup): satu akun tersedia.
    kuota
        .hapus_sehat(&b.to_string())
        .await
        .expect("hapus_sehat");
    job_dengan_redis(&db).await;
    let teks = handle_metrik().render();
    assert_eq!(nilai(&teks, &tersedia(g.dpool_id)).as_deref(), Some("1"));
    assert_eq!(nilai(&teks, &keadaan(b, "tertutup")).as_deref(), Some("1"));
    assert_eq!(nilai(&teks, &keadaan(b, "terbuka")).as_deref(), Some("0"));

    // Sakelar rute B mati: satu rute aktif, tidak ada yang dilaporkan.
    sqlx::query("UPDATE downstream_pool_rute SET aktif = false WHERE downstream_pool_id = $1 AND upstream_pool_id = $2")
        .bind(g.dpool_id)
        .bind(b)
        .execute(&su)
        .await
        .unwrap();
    job_dengan_redis(&db).await;
    let teks = handle_metrik().render();
    assert_eq!(nilai(&teks, &tersedia(g.dpool_id)).as_deref(), Some("NaN"));
    // Gauge akun tetap terbit untuk setiap upstream pool.
    assert_eq!(
        nilai(&teks, &keadaan(g.upool_id, "terbuka")).as_deref(),
        Some("1")
    );
}

/// Istirahat yang sudah lewat tidak menahan akun: pool yang sepi tidak terbaca 0 sampai TTL kunci habis.
#[tokio::test]
#[ignore]
async fn rute_akun_tersedia_menghitung_istirahat_yang_sudah_lewat_sebagai_tersedia() {
    let _ = handle_metrik();
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    let b = tambah_akun(&su, &g, &OpsiGraf::default()).await;
    let kuota = siapkan_redis(&db).await;
    for akun in [g.upool_id, b] {
        kuota
            .catat_sehat(
                &akun.to_string(),
                "uji:1",
                &HasilSehat::RateLimit {
                    retry_after: Some(std::time::Duration::from_secs(5)),
                },
                &KonfigurasiSehat::bawaan(),
                1000,
            )
            .await
            .expect("catat_sehat istirahat");
    }
    let sekarang = Utc::now();
    let job = MetrikPlatform::baru(db.clone()).dengan_redis(klien_redis());
    let jalankan = |t: DateTime<Utc>| job.jalankan(t);
    jalankan(sekarang).await.expect("siklus");
    assert_eq!(
        nilai(&handle_metrik().render(), &tersedia(g.dpool_id)).as_deref(),
        Some("0"),
        "masih istirahat"
    );
    // Siklus 10 detik kemudian: istirahat 5 detik sudah lewat, kunci belum kedaluwarsa (TTL satu jam).
    jalankan(sekarang + chrono::Duration::seconds(10))
        .await
        .expect("siklus");
    let teks = handle_metrik().render();
    assert_eq!(nilai(&teks, &tersedia(g.dpool_id)).as_deref(), Some("2"));
    assert_eq!(
        nilai(&teks, &keadaan(g.upool_id, "istirahat")).as_deref(),
        Some("1"),
        "keadaan tersimpan dilaporkan apa adanya"
    );
}

/// Redis tidak terjangkau: gauge kesehatan `NaN`, sedangkan gauge PostgreSQL tetap diperbarui dan siklus tidak gagal.
#[tokio::test]
#[ignore]
async fn redis_tak_terbaca_menerbitkan_nan_untuk_kesehatan_dan_tetap_menyegarkan_antrean() {
    let _ = handle_metrik();
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    let b = tambah_akun(&su, &g, &OpsiGraf::default()).await;
    buat_request(&su, &g, &Req::queued()).await;
    // Port 1: koneksi ditolak seketika.
    let mati = redis::Client::open("redis://127.0.0.1:1").expect("URL Redis");
    MetrikPlatform::baru(db.clone())
        .dengan_redis(mati)
        .jalankan(Utc::now())
        .await
        .expect("siklus tidak gagal karena Redis");
    let teks = handle_metrik().render();
    assert_eq!(nilai(&teks, &tersedia(g.dpool_id)).as_deref(), Some("NaN"));
    assert_eq!(
        nilai(&teks, &keadaan(b, "tertutup")).as_deref(),
        Some("NaN")
    );
    assert_eq!(angka(&teks, &kedalaman(g.upool_id, "queued")), 1.0);
}

/// Controller yang kehilangan lock menimpa gauge kesehatan dengan NaN: angka 0 yang basi tidak boleh terus menyalakan alert.
#[tokio::test]
#[ignore]
async fn kehilangan_lock_menimpa_gauge_kesehatan_rute_dengan_nan() {
    let _ = handle_metrik();
    let su = pool_su().await;
    let db = pool_controller().await;
    let g = buat_graf(&su, &OpsiGraf::default()).await;
    let b = tambah_akun(&su, &g, &OpsiGraf::default()).await;
    let kuota = siapkan_redis(&db).await;
    buka_akun(&kuota, g.upool_id).await;
    buka_akun(&kuota, b).await;
    let job = MetrikPlatform::baru(db.clone()).dengan_redis(klien_redis());
    job.jalankan(Utc::now()).await.expect("siklus");
    assert_eq!(
        nilai(&handle_metrik().render(), &tersedia(g.dpool_id)).as_deref(),
        Some("0")
    );
    job.bukan_leader();
    let teks = handle_metrik().render();
    assert_eq!(nilai(&teks, &tersedia(g.dpool_id)).as_deref(), Some("NaN"));
    assert_eq!(
        nilai(&teks, &keadaan(g.upool_id, "terbuka")).as_deref(),
        Some("NaN")
    );
}
