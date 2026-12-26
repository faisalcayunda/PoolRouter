//! Integrasi modul MFA ke PostgreSQL sungguhan (SHAA-196). Dijalankan via `make -C backend uji-pg`.
//! Semua tes `#[ignore]` karena butuh `POOLROUTER_TEST_DATABASE_URL` dan container Postgres
//! yang sudah menjalankan migrasi. Jam adalah parameter, jadi tidak ada `sleep`.
//! Semua nilai di sini sintetis.

use std::sync::Arc;

use chrono::{DateTime, Duration, TimeZone, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use poolrouter_core::admin::mfa::totp;
use poolrouter_core::admin::mfa::{
    Bukti, GalatMfa, HasilPemulihan, HasilVerifikasi, Konteks, MfaStore, UMUR_PENDAFTARAN,
};
use poolrouter_core::audit::Peran;
use poolrouter_core::secret::Brankas;

// ───────────────────────────────────────── helpers ─────────────────────────────────────────

async fn pool() -> PgPool {
    let url = std::env::var("POOLROUTER_TEST_DATABASE_URL")
        .expect("POOLROUTER_TEST_DATABASE_URL belum diset; jalankan via make uji-pg");
    PgPool::connect(&url)
        .await
        .expect("database tidak dapat dihubungi")
}

/// Reads of `audit_akses` need the superuser connection: `pr_admin_api` only has INSERT.
async fn pool_su() -> PgPool {
    let url = std::env::var("POOLROUTER_TEST_DATABASE_URL_SU")
        .expect("POOLROUTER_TEST_DATABASE_URL_SU belum diset; jalankan via make uji-pg");
    PgPool::connect(&url)
        .await
        .expect("database su tidak dapat dihubungi")
}

/// Synthetic clock at TOTP step 100 (avoid step 0 colliding with `langkah_terakhir` DEFAULT 0).
fn t0() -> DateTime<Utc> {
    Utc.timestamp_opt(100 * totp::LANGKAH_DETIK, 0).unwrap()
}

fn store(pool: &PgPool) -> MfaStore {
    let brankas = Brankas::dari_isi_kek(&"11".repeat(32)).expect("KEK sintetis valid");
    MfaStore::baru(pool.clone(), brankas)
}

/// Synthetic admin user with `platform_admin` role (audit path and role lookup).
async fn pengguna(pool: &PgPool) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO admin_user (pengguna_id, username, password_hash, aktif) \
         VALUES ($1, $2, 'x', true)",
    )
    .bind(id)
    .bind(format!("sintetis-{id}"))
    .execute(pool)
    .await
    .expect("insert admin_user");
    sqlx::query(
        "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh) \
         VALUES ($1, 'platform_admin', $1)",
    )
    .bind(id)
    .execute(pool)
    .await
    .expect("insert peran");
    id
}

/// The actor of a self-service call; the session row is made by [`sesi`] when a test needs one.
fn konteks(id: Uuid) -> Konteks {
    Konteks {
        pengguna_id: id,
        peran: Peran::PlatformAdmin,
        sesi_id: Uuid::now_v7(),
        sumber_ip: "10.0.0.1".into(),
    }
}

/// One `admin_session` row for `pengguna_id`; returns its id. `kedaluwarsa_at` is far ahead.
async fn sesi(pool: &PgPool, pengguna_id: Uuid) -> Uuid {
    let sesi_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO admin_session (sesi_id, token_sha256, pengguna_id, kedaluwarsa_at) \
         VALUES ($1, decode($2, 'hex'), $3, now() + interval '8 hours')",
    )
    .bind(sesi_id)
    .bind(sesi_id.simple().to_string().repeat(2))
    .bind(pengguna_id)
    .execute(pool)
    .await
    .expect("insert admin_session");
    sesi_id
}

async fn jumlah_sesi(pool: &PgPool, pengguna_id: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM admin_session WHERE pengguna_id = $1")
        .bind(pengguna_id)
        .fetch_one(pool)
        .await
        .expect("hitung sesi")
}

/// The one Prometheus recorder of this test process (`install_recorder` works once).
fn metrik() -> &'static metrics_exporter_prometheus::PrometheusHandle {
    static HANDLE: std::sync::OnceLock<metrics_exporter_prometheus::PrometheusHandle> =
        std::sync::OnceLock::new();
    HANDLE.get_or_init(|| {
        metrics_exporter_prometheus::PrometheusBuilder::new()
            .install_recorder()
            .expect("metrics recorder sekali per proses")
    })
}

/// A user with an active TOTP at step 100; returns the base32 secret.
async fn aktifkan(s: &MfaStore, id: Uuid) -> String {
    let daftar = s.daftar(&konteks(id), t0()).await.expect("daftar");
    let kode = totp::hitung(daftar.rahasia(), 100);
    s.konfirmasi(&konteks(id), &kode, t0())
        .await
        .expect("konfirmasi");
    daftar.rahasia().to_owned()
}

// ───────────────────────────────────────── AC-4 ─────────────────────────────────────────

#[tokio::test]
#[ignore]
async fn ac4_tolerance_window_accepts_minus_zero_plus_one() {
    const SECRET: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
    let detik = 1_111_111_111_i64;
    let langkah = detik / totp::LANGKAH_DETIK;

    let kode = totp::hitung(SECRET, langkah as u64);
    let sekarang = Utc.timestamp_opt(detik, 0).unwrap();
    assert_eq!(totp::cocok(SECRET, &kode, sekarang), Some(langkah as u64));

    let kode_lama = totp::hitung(SECRET, (langkah - 1) as u64);
    assert_eq!(
        totp::cocok(SECRET, &kode_lama, sekarang),
        Some((langkah - 1) as u64)
    );
    let kode_depan = totp::hitung(SECRET, (langkah + 1) as u64);
    assert_eq!(
        totp::cocok(SECRET, &kode_depan, sekarang),
        Some((langkah + 1) as u64)
    );
    let kode_min2 = totp::hitung(SECRET, (langkah - 2) as u64);
    assert_eq!(totp::cocok(SECRET, &kode_min2, sekarang), None);
    let kode_plus2 = totp::hitung(SECRET, (langkah + 2) as u64);
    assert_eq!(totp::cocok(SECRET, &kode_plus2, sekarang), None);
}

// ───────────────────────────────────────── AC-3 ─────────────────────────────────────────

#[derive(Clone)]
struct PenangkapLog(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for PenangkapLog {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::writer::MakeWriter<'a> for PenangkapLog {
    type Writer = Self;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[tokio::test]
#[ignore]
async fn ac3_no_secret_leak_in_tracing_logs() {
    use tracing_subscriber::filter::LevelFilter;

    let penangkap = PenangkapLog(Arc::new(std::sync::Mutex::new(Vec::new())));
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(LevelFilter::DEBUG)
        .with_writer(penangkap.clone())
        .with_ansi(false)
        .finish();

    let _guard = tracing::subscriber::set_default(subscriber);

    let pool = pool().await;
    let s = store(&pool);
    let id = pengguna(&pool).await;

    let daftar = s.daftar(&konteks(id), t0()).await.expect("daftar");
    let rahasia = daftar.rahasia().to_string();
    let kode = totp::hitung(daftar.rahasia(), 100);
    let k = konteks(id);
    let pemulihan = s.konfirmasi(&k, &kode, t0()).await.expect("konfirmasi");
    let kode_pemulihan = pemulihan.daftar()[0].clone();
    let _ = s
        .pakai_kode_pemulihan(id, &kode_pemulihan, "10.0.0.1", "sesi-uji", t0())
        .await;
    // Every path of the self-service calls, failures included.
    let kode_101 = totp::hitung(daftar.rahasia(), 101);
    let _ = s
        .verifikasi_sesi(&k, Bukti::Totp("000000"), t0() + Duration::seconds(30))
        .await;
    let _ = s
        .verifikasi_sesi(&k, Bukti::Totp(&kode_101), t0() + Duration::seconds(30))
        .await;
    let kode_102 = totp::hitung(daftar.rahasia(), 102);
    let baru = s
        .ganti_kode_pemulihan(&k, &kode_102, t0() + Duration::seconds(60))
        .await
        .expect("ganti");
    let kode_baru = baru.daftar()[0].clone();
    let _ = s
        .nonaktifkan(
            &k,
            Bukti::Pemulihan("SALAHSALAH"),
            t0() + Duration::seconds(60),
        )
        .await;

    drop(_guard);

    let logs = String::from_utf8_lossy(&penangkap.0.lock().unwrap()).to_string();
    for nilai in [
        rahasia.as_str(),
        kode.as_str(),
        kode_101.as_str(),
        kode_102.as_str(),
        kode_pemulihan.as_str(),
        kode_baru.as_str(),
    ] {
        assert!(
            !logs.contains(nilai),
            "log membocorkan nilai sintetis: {nilai}"
        );
    }
}

// ───────────────────────────────────────── AC-5 ─────────────────────────────────────────

#[tokio::test]
#[ignore]
async fn ac5_parallel_verification_exactly_one_accept() {
    let pool = pool().await;
    let s = store(&pool);
    let id = pengguna(&pool).await;

    let daftar = s.daftar(&konteks(id), t0()).await.expect("daftar");
    let kode_100 = totp::hitung(daftar.rahasia(), 100);
    s.konfirmasi(&konteks(id), &kode_100, t0())
        .await
        .expect("konfirmasi");

    // Step 101 is in window of t0+30s; 10 verifikasi paralel: hanya satu diterima.
    let kode_101 = totp::hitung(daftar.rahasia(), 101);
    let sekarang = t0() + Duration::seconds(30);

    let handles: Vec<_> = (0..10)
        .map(|_| {
            let s = s.clone();
            let kode = kode_101.clone();
            tokio::spawn(async move { s.verifikasi(id, &kode, sekarang).await })
        })
        .collect();

    let mut diterima = 0;
    for h in handles {
        if let HasilVerifikasi::Terima { langkah } = h.await.expect("task") {
            assert_eq!(langkah, 101);
            diterima += 1;
        }
    }
    assert_eq!(diterima, 1, "anti-replay: tepat satu yang diterima");
}

#[tokio::test]
#[ignore]
async fn ac5_older_step_rejected_even_within_window() {
    let pool = pool().await;
    let s = store(&pool);
    let id = pengguna(&pool).await;

    let daftar = s.daftar(&konteks(id), t0()).await.expect("daftar");
    let kode_100 = totp::hitung(daftar.rahasia(), 100);
    s.konfirmasi(&konteks(id), &kode_100, t0())
        .await
        .expect("konfirmasi");

    // Step 100 sudah terpakai (langkah_terakhir=100), jadi ditolak walau masih di jendela.
    let hasil = s
        .verifikasi(id, &kode_100, t0() + Duration::seconds(15))
        .await;
    assert!(matches!(
        hasil,
        HasilVerifikasi::Tolak(GalatMfa::KodeTidakCocok)
    ));
}

// ───────────────────────────────────────── AC-6 ─────────────────────────────────────────

#[tokio::test]
#[ignore]
async fn ac6_ciphertext_dari_pengguna_lain_gagal_didekripsi() {
    let pool = pool().await;
    let s = store(&pool);
    let a = pengguna(&pool).await;
    let b = pengguna(&pool).await;

    let daftar_a = s.daftar(&konteks(a), t0()).await.expect("daftar A");
    let _daftar_b = s.daftar(&konteks(b), t0()).await.expect("daftar B");

    // Salin ciphertext A ke baris B (simulasi penyalinan baris).
    sqlx::query(
        "UPDATE pengguna_mfa SET secret_ciphertext=a.secret_ciphertext, \
                secret_dek_terbungkus=a.secret_dek_terbungkus, secret_nonce=a.secret_nonce, kek_id=a.kek_id \
         FROM pengguna_mfa a WHERE pengguna_mfa.pengguna_id=$1 AND a.pengguna_id=$2",
    )
    .bind(b)
    .bind(a)
    .execute(&pool)
    .await
    .expect("salin amplop");

    let kode_a = totp::hitung(daftar_a.rahasia(), 100);
    let hasil = s.konfirmasi(&konteks(b), &kode_a, t0()).await;
    assert!(
        matches!(hasil, Err(GalatMfa::Brankas(_))),
        "AAD pengguna_id harus menolak amplop asing"
    );
}

// ───────────────────────────────────────── AC-7 ─────────────────────────────────────────

#[tokio::test]
#[ignore]
async fn ac7_kode_pemulihan_satu_kali_dan_audit() {
    let pool = pool().await;
    let s = store(&pool);
    let id = pengguna(&pool).await;
    let daftar = s.daftar(&konteks(id), t0()).await.expect("daftar");
    let kode_100 = totp::hitung(daftar.rahasia(), 100);
    let kode = s
        .konfirmasi(&konteks(id), &kode_100, t0())
        .await
        .expect("konfirmasi");
    let contoh = kode.daftar()[0].clone();

    let handle = metrik();

    let handles: Vec<_> = (0..10)
        .map(|_| {
            let s = s.clone();
            let kode = contoh.clone();
            tokio::spawn(async move {
                s.pakai_kode_pemulihan(id, &kode, "10.0.0.1", "sesi-uji", t0())
                    .await
            })
        })
        .collect();

    let mut diterima = 0;
    for h in handles {
        if let HasilPemulihan::Terima {
            sisa_kode_pemulihan,
        } = h.await.expect("task")
        {
            assert_eq!(sisa_kode_pemulihan, 9);
            diterima += 1;
        }
    }
    assert_eq!(diterima, 1, "single-use: tepat satu yang diterima");

    let su = pool_su().await;
    let audit: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_akses WHERE pengguna_id=$1 AND aksi='pakai_kode_pemulihan'",
    )
    .bind(id)
    .fetch_one(&su)
    .await
    .expect("hitung audit");
    assert_eq!(audit, 1, "satu baris audit_akses");

    let filter: serde_json::Value = sqlx::query_scalar(
        "SELECT filter_kueri FROM audit_akses WHERE pengguna_id=$1 AND aksi='pakai_kode_pemulihan'",
    )
    .bind(id)
    .fetch_one(&su)
    .await
    .expect("filter kueri");
    assert!(
        filter.get("kode_id").is_some(),
        "filter_kueri.kode_id wajib ada"
    );

    let snapshot = handle.render();
    assert!(
        snapshot.contains("poolrouter_mfa_kode_pemulihan_total 1"),
        "metrik naik tepat satu: {snapshot}"
    );
}

// ───────────────────────────────────────── ADR-0011: self-service ─────────────────────────────────

#[tokio::test]
#[ignore]
async fn daftar_menyimpan_waktu_mulai_dari_jam_pemanggil_dan_melaporkan_kedaluwarsa() {
    let pool = pool().await;
    let s = store(&pool);
    let id = pengguna(&pool).await;
    let mulai = t0() + Duration::minutes(3);
    let d = s.daftar(&konteks(id), mulai).await.expect("daftar");
    assert_eq!(d.kedaluwarsa_at, mulai + UMUR_PENDAFTARAN);
    let tersimpan: DateTime<Utc> =
        sqlx::query_scalar("SELECT didaftarkan_at FROM pengguna_mfa WHERE pengguna_id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("didaftarkan_at");
    assert_eq!(
        tersimpan, mulai,
        "jam yang disuntikkan, bukan now() basis data"
    );
    // Starting again replaces the secret and restarts the clock.
    let lagi = mulai + Duration::minutes(4);
    let d2 = s.daftar(&konteks(id), lagi).await.expect("daftar ulang");
    assert_ne!(d.rahasia(), d2.rahasia());
    let tersimpan: DateTime<Utc> =
        sqlx::query_scalar("SELECT didaftarkan_at FROM pengguna_mfa WHERE pengguna_id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("didaftarkan_at");
    assert_eq!(tersimpan, lagi);
}

#[tokio::test]
#[ignore]
async fn konfirmasi_menolak_secret_lebih_tua_dari_sepuluh_menit_dan_menerima_tepat_sepuluh() {
    let pool = pool().await;
    let s = store(&pool);
    let id = pengguna(&pool).await;
    let d = s.daftar(&konteks(id), t0()).await.expect("daftar");

    let terlambat = t0() + UMUR_PENDAFTARAN + Duration::seconds(1);
    let kode = totp::hitung(
        d.rahasia(),
        (terlambat.timestamp() / totp::LANGKAH_DETIK) as u64,
    );
    let hasil = s.konfirmasi(&konteks(id), &kode, terlambat).await;
    assert!(
        matches!(hasil, Err(GalatMfa::PendaftaranKedaluwarsa)),
        "10 menit + 1 detik harus ditolak"
    );
    let status: String =
        sqlx::query_scalar("SELECT status FROM pengguna_mfa WHERE pengguna_id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("status");
    assert_eq!(status, "menunggu_konfirmasi", "tetap tertunda, tidak aktif");

    let pas = t0() + UMUR_PENDAFTARAN;
    let kode = totp::hitung(d.rahasia(), (pas.timestamp() / totp::LANGKAH_DETIK) as u64);
    s.konfirmasi(&konteks(id), &kode, pas)
        .await
        .expect("tepat 10 menit masih diterima");
}

#[tokio::test]
#[ignore]
async fn konfirmasi_tanpa_baris_atau_sudah_aktif_adalah_keadaan_tidak_cocok() {
    let pool = pool().await;
    let s = store(&pool);
    let id = pengguna(&pool).await;
    assert!(matches!(
        s.konfirmasi(&konteks(id), "123456", t0()).await,
        Err(GalatMfa::KeadaanTidakCocok)
    ));
    let rahasia = aktifkan(&s, id).await;
    let kode = totp::hitung(&rahasia, 101);
    assert!(matches!(
        s.konfirmasi(&konteks(id), &kode, t0() + Duration::seconds(30))
            .await,
        Err(GalatMfa::KeadaanTidakCocok)
    ));
    // And `daftar` does not downgrade an active enrolment.
    assert!(matches!(
        s.daftar(&konteks(id), t0()).await,
        Err(GalatMfa::KeadaanTidakCocok)
    ));
}

#[tokio::test]
#[ignore]
async fn konfirmasi_menghapus_kode_pemulihan_lama_membuat_sepuluh_baru_dan_satu_transaksi() {
    let _ = metrik(); // the recorder must exist before the counter moves
    let pool = pool().await;
    let s = store(&pool);
    let id = pengguna(&pool).await;
    // Leftovers of an earlier enrolment: a used and an unused code.
    for dipakai in [false, true] {
        sqlx::query(
            "INSERT INTO kode_pemulihan_mfa (kode_id, pengguna_id, kode_hash, dipakai_at) \
             VALUES ($1, $2, '$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA', CASE WHEN $3 THEN now() END)",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(dipakai)
        .execute(&pool)
        .await
        .expect("kode lama");
    }
    let ini = sesi(&pool, id).await;
    let lain1 = sesi(&pool, id).await;
    let lain2 = sesi(&pool, id).await;
    let orang_lain = sesi(&pool, pengguna(&pool).await).await;

    let d = s.daftar(&konteks(id), t0()).await.expect("daftar");
    let kode = totp::hitung(d.rahasia(), 100);
    let k = Konteks {
        sesi_id: ini,
        ..konteks(id)
    };
    let baru = s.konfirmasi(&k, &kode, t0()).await.expect("konfirmasi");
    assert_eq!(baru.jumlah(), 10);

    let hash_lama: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM kode_pemulihan_mfa WHERE pengguna_id = $1 AND kode_hash LIKE '%c2FsdA%'",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .expect("hitung");
    assert_eq!(hash_lama, 0, "kode lama (terpakai atau tidak) dihapus");
    let semua: i64 =
        sqlx::query_scalar("SELECT count(*) FROM kode_pemulihan_mfa WHERE pengguna_id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("hitung");
    assert_eq!(semua, 10);

    // The same transaction: other sessions gone, this one kept and stamped, one audit row.
    assert_eq!(jumlah_sesi(&pool, id).await, 1);
    let sisa: Uuid = sqlx::query_scalar("SELECT sesi_id FROM admin_session WHERE pengguna_id = $1")
        .bind(id)
        .fetch_one(&pool)
        .await
        .expect("sesi");
    assert_eq!(sisa, ini);
    assert_ne!(sisa, lain1);
    assert_ne!(sisa, lain2);
    let cap: Option<DateTime<Utc>> =
        sqlx::query_scalar("SELECT mfa_terverifikasi_at FROM admin_session WHERE sesi_id = $1")
            .bind(ini)
            .fetch_one(&pool)
            .await
            .expect("cap");
    assert_eq!(cap, Some(t0()));
    let orang_lain_ada: i64 =
        sqlx::query_scalar("SELECT count(*) FROM admin_session WHERE sesi_id = $1")
            .bind(orang_lain)
            .fetch_one(&pool)
            .await
            .expect("sesi orang lain");
    assert_eq!(orang_lain_ada, 1, "sesi pengguna lain tidak tersentuh");

    let su = pool_su().await;
    let baris: Vec<(String, String, Option<Uuid>, String)> = sqlx::query_as(
        "SELECT aksi, hasil, target_pengguna_id, peran FROM audit_akses \
         WHERE pengguna_id = $1 AND aksi = 'daftar_mfa' AND filter_kueri ->> 'tahap' = 'konfirmasi'",
    )
    .bind(id)
    .fetch_all(&su)
    .await
    .expect("audit");
    assert_eq!(baris.len(), 1);
    assert_eq!(baris[0].1, "diizinkan");
    assert_eq!(baris[0].2, Some(id));
    assert_eq!(
        baris[0].3, "platform_admin",
        "peran dari konteks, bukan Auditor tetap"
    );

    // The counter of changes moved, labelled by the audit action.
    assert!(
        metrik()
            .render()
            .contains("poolrouter_mfa_perubahan_total{aksi=\"daftar_mfa\"}"),
        "{}",
        metrik().render()
    );
}

#[tokio::test]
#[ignore]
async fn konfirmasi_yang_gagal_tidak_mengubah_apa_pun() {
    let pool = pool().await;
    let s = store(&pool);
    let id = pengguna(&pool).await;
    let _lain = sesi(&pool, id).await;
    let ini = sesi(&pool, id).await;
    s.daftar(&konteks(id), t0()).await.expect("daftar");
    let k = Konteks {
        sesi_id: ini,
        ..konteks(id)
    };
    let hasil = s.konfirmasi(&k, "000000", t0()).await;
    assert!(matches!(hasil, Err(GalatMfa::KodeTidakCocok)));
    assert_eq!(
        jumlah_sesi(&pool, id).await,
        2,
        "tidak ada sesi yang dicabut"
    );
    let su = pool_su().await;
    let audit: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_akses \
         WHERE pengguna_id = $1 AND aksi = 'daftar_mfa' AND filter_kueri ->> 'tahap' = 'konfirmasi'",
    )
    .bind(id)
    .fetch_one(&su)
    .await
    .expect("audit");
    assert_eq!(
        audit, 0,
        "baris konfirmasi hanya untuk keberhasilan; penolakan dicatat terpisah"
    );
}

#[tokio::test]
#[ignore]
async fn nonaktifkan_menghapus_semuanya_dalam_satu_transaksi_dan_gagal_tanpa_efek() {
    let pool = pool().await;
    let s = store(&pool);
    let id = pengguna(&pool).await;
    let rahasia = aktifkan(&s, id).await;
    let ini = sesi(&pool, id).await;
    let _lain = sesi(&pool, id).await;
    sqlx::query("UPDATE admin_session SET mfa_terverifikasi_at = now() WHERE sesi_id = $1")
        .bind(ini)
        .execute(&pool)
        .await
        .expect("cap");
    let k = Konteks {
        sesi_id: ini,
        ..konteks(id)
    };

    // A wrong code changes nothing.
    let salah = s
        .nonaktifkan(&k, Bukti::Totp("000000"), t0() + Duration::seconds(30))
        .await;
    assert!(matches!(salah, Err(GalatMfa::KodeTidakCocok)));
    let ada: i64 = sqlx::query_scalar("SELECT count(*) FROM pengguna_mfa WHERE pengguna_id = $1")
        .bind(id)
        .fetch_one(&pool)
        .await
        .expect("mfa");
    assert_eq!(ada, 1);
    assert_eq!(jumlah_sesi(&pool, id).await, 2);

    let kode = totp::hitung(&rahasia, 101);
    s.nonaktifkan(&k, Bukti::Totp(&kode), t0() + Duration::seconds(30))
        .await
        .expect("nonaktifkan");
    let ada: i64 = sqlx::query_scalar("SELECT count(*) FROM pengguna_mfa WHERE pengguna_id = $1")
        .bind(id)
        .fetch_one(&pool)
        .await
        .expect("mfa");
    assert_eq!(ada, 0);
    let kode_sisa: i64 =
        sqlx::query_scalar("SELECT count(*) FROM kode_pemulihan_mfa WHERE pengguna_id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("kode");
    assert_eq!(kode_sisa, 0);
    assert_eq!(jumlah_sesi(&pool, id).await, 1);
    let cap: Option<DateTime<Utc>> =
        sqlx::query_scalar("SELECT mfa_terverifikasi_at FROM admin_session WHERE sesi_id = $1")
            .bind(ini)
            .fetch_one(&pool)
            .await
            .expect("cap");
    assert_eq!(cap, None, "stempel sesi ini dibersihkan");
    // Nothing active any more: a second call is a state mismatch.
    assert!(matches!(
        s.nonaktifkan(&k, Bukti::Totp(&kode), t0() + Duration::seconds(60))
            .await,
        Err(GalatMfa::KeadaanTidakCocok)
    ));
}

#[tokio::test]
#[ignore]
async fn keadaan_melaporkan_aktif_dan_waktu_konfirmasi() {
    let pool = pool().await;
    let s = store(&pool);
    let id = pengguna(&pool).await;
    let kosong = s.keadaan(id).await.expect("keadaan");
    assert!(!kosong.aktif && kosong.dikonfirmasi_at.is_none());
    s.daftar(&konteks(id), t0()).await.expect("daftar");
    let tertunda = s.keadaan(id).await.expect("keadaan");
    assert!(!tertunda.aktif && tertunda.dikonfirmasi_at.is_none());
    aktifkan(&s, id).await;
    let aktif = s.keadaan(id).await.expect("keadaan");
    assert!(aktif.aktif);
    assert_eq!(aktif.dikonfirmasi_at, Some(t0()));
}
