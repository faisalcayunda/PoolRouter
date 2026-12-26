//! Bootstrap platform admin pertama (AC-39), termasuk beberapa bootstrap bersamaan (ARC-238),
//! terhadap PostgreSQL sungguhan sebagai `pr_admin_api`.
//!
//! Bootstrap hanya sah saat `admin_user` kosong, sedangkan basis data `uji-pg` dipakai bersama semua
//! binary uji. Karena itu binary ini berdiri sendiri dan dijalankan PALING AWAL di `uji-pg-cargo`
//! (baris pertama target itu di `backend/Makefile`). `#[ignore]`: butuh `POOLROUTER_TEST_DATABASE_URL`.

use std::io;
use std::str::FromStr;

use chrono::Utc;
use poolrouter_cli::migrasi::{ALASAN_BOOTSTRAP, HasilBootstrap, bootstrap_admin};
use poolrouter_cli::{GalatCli, Konteks, PembacaPassword, Perintah, jalankan};
use poolrouter_core::admin::kelola_pengguna::GalatKelola;
use poolrouter_core::admin::password::verifikasi_password;
use poolrouter_core::audit::Alasan;
use poolrouter_core::config::Environment;
use sqlx::postgres::PgConnectOptions;
use sqlx::{Connection, PgConnection, PgPool};
use zeroize::Zeroizing;

const NILAI_UJI: &str = "nilai-uji-sintetis-qx-01";

struct PasswordSintetis;

impl PembacaPassword for PasswordSintetis {
    fn baca_password_baru(&mut self) -> io::Result<Zeroizing<String>> {
        Ok(Zeroizing::new(NILAI_UJI.to_owned()))
    }

    fn baca_baris_subjek(&mut self) -> io::Result<String> {
        Ok("subjek-sintetis-dari-stdin".to_owned())
    }
}

async fn pool(var: &str) -> PgPool {
    let url = std::env::var(var)
        .unwrap_or_else(|_| panic!("{var} belum diset; jalankan lewat `make -C backend uji-pg`"));
    PgPool::connect(&url)
        .await
        .expect("database tidak dapat dihubungi")
}

fn bootstrap(username: &str) -> Perintah {
    Perintah::Bootstrap {
        username: username.to_owned(),
        alasan: Alasan::baru("bootstrap lingkungan uji ARC-55").unwrap(),
    }
}

/// Satu percobaan bootstrap dengan keluarannya sendiri, supaya beberapa bisa jalan bersamaan.
async fn coba(k: &Konteks, username: &str) -> (String, Result<(), GalatCli>, Vec<u8>) {
    let mut out = Vec::new();
    let r = jalankan(bootstrap(username), k, &mut PasswordSintetis, &mut out).await;
    (username.to_owned(), r, out)
}

#[tokio::test]
#[ignore]
async fn bootstrap_bersamaan_hanya_satu_berhasil_dan_hanya_saat_tabel_kosong() {
    let admin = pool("POOLROUTER_TEST_DATABASE_URL").await;
    let su = pool("POOLROUTER_TEST_DATABASE_URL_SU").await;
    let jumlah: i64 = sqlx::query_scalar("SELECT count(*) FROM admin_user")
        .fetch_one(&su)
        .await
        .unwrap();
    assert_eq!(
        jumlah, 0,
        "prasyarat: admin_user harus kosong; binary ini wajib jalan pertama di uji-pg-cargo"
    );

    // Empat bootstrap bersamaan pada tabel kosong (advisory lock lalu `EXISTS` pada READ COMMITTED):
    // tepat satu menang, sisanya ditolak. Tanpa lock, semuanya melihat tabel kosong dan semuanya masuk.
    // Trigger sementara menunda penyisipan admin_user 0,3 detik supaya jendela balapan lebar dan uji
    // ini gagal bila lock dibuang, bukan bergantung pada nasib penjadwalan.
    sqlx::query(
        "CREATE FUNCTION uji_bootstrap_lambat() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN PERFORM pg_sleep(0.3); RETURN NEW; END $$",
    )
    .execute(&su)
    .await
    .unwrap();
    sqlx::query(
        "CREATE TRIGGER uji_bootstrap_lambat BEFORE INSERT ON admin_user \
         FOR EACH ROW EXECUTE FUNCTION uji_bootstrap_lambat()",
    )
    .execute(&su)
    .await
    .unwrap();
    let k = Konteks {
        pool: admin,
        env: Environment::Ci,
        seed_password: None,
        oidc_issuer: None,
        sekarang: Utc::now(),
    };
    let hasil = tokio::join!(
        coba(&k, "admin-balap-0"),
        coba(&k, "admin-balap-1"),
        coba(&k, "admin-balap-2"),
        coba(&k, "admin-balap-3"),
    );
    let hasil = [hasil.0, hasil.1, hasil.2, hasil.3];
    sqlx::query("DROP TRIGGER uji_bootstrap_lambat ON admin_user")
        .execute(&su)
        .await
        .unwrap();
    sqlx::query("DROP FUNCTION uji_bootstrap_lambat()")
        .execute(&su)
        .await
        .unwrap();
    let menang: Vec<_> = hasil.iter().filter(|(_, r, _)| r.is_ok()).collect();
    assert_eq!(menang.len(), 1, "tepat satu bootstrap bersamaan berhasil");
    for (nama, r, out) in &hasil {
        if let Err(e) = r {
            assert!(
                matches!(e, GalatCli::Kelola(GalatKelola::BootstrapDitolak)),
                "{nama}: {e}"
            );
            assert_ne!(e.kode_keluar(), 0);
            assert!(
                out.is_empty(),
                "bootstrap yang ditolak tidak mencetak apa pun"
            );
        }
    }
    let (pemenang, _, out) = menang[0];
    let teks = String::from_utf8(out.clone()).unwrap();
    assert!(teks.contains(pemenang));
    assert!(!teks.contains(NILAI_UJI), "password tidak boleh tercetak");
    let semua: Vec<String> = sqlx::query_scalar("SELECT username FROM admin_user")
        .fetch_all(&su)
        .await
        .unwrap();
    assert_eq!(
        semua,
        vec![pemenang.clone()],
        "tabel pengguna berisi satu admin"
    );

    let (aktif, hash, peran): (bool, String, String) = sqlx::query_as(
        "SELECT u.aktif, u.password_hash, p.peran FROM admin_user u \
         JOIN admin_user_peran p USING (pengguna_id) WHERE u.username = $1",
    )
    .bind(pemenang)
    .fetch_one(&su)
    .await
    .unwrap();
    assert!(aktif);
    assert!(hash.starts_with("$argon2id$"));
    assert_eq!(peran, "platform_admin");

    let (akses, konfigurasi): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM audit_akses WHERE aksi = 'ubah_peran' \
                   AND filter_kueri->>'target' = $1), \
                (SELECT count(*) FROM audit_konfigurasi WHERE entitas_jenis = 'admin_user' \
                   AND nilai_baru->>'username' = $1)",
    )
    .bind(pemenang)
    .fetch_one(&su)
    .await
    .unwrap();
    assert_eq!((akses, konfigurasi), (1, 1));

    // Bootstrap kedua ditolak karena tabel sudah berisi, dan tidak menulis apa pun.
    let mut out = Vec::new();
    let e = jalankan(
        bootstrap("admin-kedua"),
        &k,
        &mut PasswordSintetis,
        &mut out,
    )
    .await
    .unwrap_err();
    assert!(matches!(e, GalatCli::Kelola(GalatKelola::BootstrapDitolak)));
    assert_ne!(e.kode_keluar(), 0);
    let ada: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM admin_user WHERE username = 'admin-kedua')",
    )
    .fetch_one(&su)
    .await
    .unwrap();
    assert!(!ada);
}

const BASIS_SALINAN_ADMIN_API: &str = "poolrouter_boot_env";
const BASIS_SALINAN_OWNER: &str = "poolrouter_boot_env_owner";
const PASSWORD_ENV: &str = "nilai-uji-sintetis-env-02";

fn opsi(var: &str) -> PgConnectOptions {
    let url = std::env::var(var)
        .unwrap_or_else(|_| panic!("{var} belum diset; jalankan lewat `make -C backend uji-pg`"));
    PgConnectOptions::from_str(&url).expect("URL basis data sah")
}

async fn hitung(su: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(su).await.unwrap()
}

/// Bootstrap dari `POOLROUTER_BOOTSTRAP_ADMIN_*` (ADR-0013), logika yang dipanggil job `migrate`. Berjalan di
/// SALINAN basis data uji (`CREATE DATABASE ... TEMPLATE`), bukan di basis data bersama: uji lain di berkas ini
/// mewajibkan `admin_user` kosong, dan tabel audit append-only sehingga baris tidak bisa dibersihkan.
/// Namanya diawali `a_` agar urut paling awal; uji ini sendiri hanya menyentuh salinan. Koneksi ke templat
/// tidak boleh ada saat menyalin, jadi koneksi pemeliharaan memakai basis data `postgres`.
/// `var_url` memilih role yang menjalankan bootstrap; tiap pemanggil memakai salinannya sendiri.
async fn admin_dari_env_dibuat_hanya_saat_tabel_kosong_dan_aman_diulang(
    var_url: &str,
    basis_salinan: &str,
) {
    let su_opts = opsi("POOLROUTER_TEST_DATABASE_URL_SU");
    let templat = su_opts
        .get_database()
        .expect("nama basis data uji")
        .to_owned();
    let mut pemeliharaan = PgConnection::connect_with(&su_opts.clone().database("postgres"))
        .await
        .expect("koneksi pemeliharaan");
    for sql in [
        format!("DROP DATABASE IF EXISTS {basis_salinan} WITH (FORCE)"),
        format!("CREATE DATABASE {basis_salinan} TEMPLATE {templat}"),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&mut pemeliharaan)
            .await
            .expect("salinan basis data uji");
    }
    let su = PgPool::connect_with(su_opts.database(basis_salinan))
        .await
        .unwrap();
    let admin = PgPool::connect_with(opsi(var_url).database(basis_salinan))
        .await
        .unwrap();
    assert_eq!(
        hitung(&su, "SELECT count(*) FROM admin_user").await,
        0,
        "prasyarat: templat harus kosong; uji ini jalan sebelum bootstrap lain di berkas ini"
    );

    // Password yang melanggar kebijakan ditolak tanpa menulis apa pun.
    let e = bootstrap_admin(&admin, "admin-env", "pendek-123")
        .await
        .unwrap_err();
    assert!(matches!(e, GalatKelola::Password(_)), "{e}");
    assert!(!e.to_string().contains("pendek-123"));
    assert_eq!(hitung(&su, "SELECT count(*) FROM admin_user").await, 0);

    // Tabel kosong: admin dibuat, lengkap dengan dua baris audit yang membawa alasan job migrate.
    let HasilBootstrap::Dibuat(id) = bootstrap_admin(&admin, "admin-env", PASSWORD_ENV)
        .await
        .unwrap()
    else {
        panic!("tabel kosong harus membuat admin");
    };
    let (aktif, hash, peran): (bool, String, String) = sqlx::query_as(
        "SELECT u.aktif, u.password_hash, p.peran FROM admin_user u \
         JOIN admin_user_peran p USING (pengguna_id) WHERE u.pengguna_id = $1",
    )
    .bind(id)
    .fetch_one(&su)
    .await
    .unwrap();
    assert!(aktif && peran == "platform_admin");
    assert!(hash.starts_with("$argon2id$"));
    assert!(verifikasi_password(PASSWORD_ENV, &hash));
    let (alasan_akses, alasan_konfigurasi): (String, String) = sqlx::query_as(
        "SELECT (SELECT alasan FROM audit_akses WHERE aksi = 'ubah_peran' \
                   AND filter_kueri->>'target' = 'admin-env'), \
                (SELECT alasan FROM audit_konfigurasi WHERE entitas_jenis = 'admin_user' \
                   AND nilai_baru->>'username' = 'admin-env')",
    )
    .fetch_one(&su)
    .await
    .unwrap();
    assert_eq!(alasan_akses, ALASAN_BOOTSTRAP);
    assert_eq!(alasan_konfigurasi, ALASAN_BOOTSTRAP);

    // Diulang (variabel lupa dihapus), juga dengan nama lain, dan sesudah admin dinonaktifkan: tidak ada
    // yang berubah. `EXISTS` menghitung akun nonaktif, jadi admin tidak pernah dibuat ulang.
    for (username, nonaktifkan) in [
        ("admin-env", false),
        ("admin-lain", false),
        ("admin-env", true),
    ] {
        if nonaktifkan {
            sqlx::query("UPDATE admin_user SET aktif = false")
                .execute(&su)
                .await
                .unwrap();
        }
        let hasil = bootstrap_admin(&admin, username, PASSWORD_ENV)
            .await
            .unwrap();
        assert_eq!(
            hasil,
            HasilBootstrap::SudahAda,
            "{username}, nonaktif={nonaktifkan}"
        );
        assert_eq!(hitung(&su, "SELECT count(*) FROM admin_user").await, 1);
        assert_eq!(
            hitung(&su, "SELECT count(*) FROM admin_user_peran").await,
            1
        );
        assert_eq!(
            hitung(
                &su,
                "SELECT count(*) FROM audit_akses WHERE aksi = 'ubah_peran'"
            )
            .await,
            1
        );
        assert_eq!(
            hitung(
                &su,
                "SELECT count(*) FROM audit_konfigurasi WHERE entitas_jenis = 'admin_user'"
            )
            .await,
            1
        );
    }

    admin.close().await;
    su.close().await;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP DATABASE IF EXISTS {basis_salinan} WITH (FORCE)"
    )))
    .execute(&mut pemeliharaan)
    .await
    .unwrap();
}

/// Sebagai `pr_admin_api`, role yang dipakai uji lain di berkas ini.
#[tokio::test]
#[ignore]
async fn a_admin_dari_env_sebagai_pr_admin_api() {
    admin_dari_env_dibuat_hanya_saat_tabel_kosong_dan_aman_diulang(
        "POOLROUTER_TEST_DATABASE_URL",
        BASIS_SALINAN_ADMIN_API,
    )
    .await;
}

/// Sebagai `poolrouter_owner`, role job `migrate` sungguhan (login langsung, bukan `SET ROLE`): pemilik tabel
/// harus bisa membuat admin pertama, lengkap dengan dua baris audit. Kegagalan di sini berarti job migrate
/// di produksi gagal, bukan uji yang perlu dilonggarkan.
#[tokio::test]
#[ignore]
async fn a_admin_dari_env_sebagai_owner_seperti_job_migrate() {
    admin_dari_env_dibuat_hanya_saat_tabel_kosong_dan_aman_diulang(
        "POOLROUTER_TEST_DATABASE_URL_OWNER",
        BASIS_SALINAN_OWNER,
    )
    .await;
}
