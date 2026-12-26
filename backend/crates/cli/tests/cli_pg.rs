//! `backend-cli` terhadap PostgreSQL sungguhan (AC-39, AC-41, AC-42), lewat entrypoint yang sama
//! dengan binary dan role `pr_admin_api`. Baris audit dibaca lewat superuser karena `pr_admin_api`
//! hanya punya INSERT pada `audit_akses`. `#[ignore]`: dijalankan `make -C backend uji-pg`.
//!
//! Basis data dipakai bersama binary lain, jadi setiap uji membuat pengguna sintetis bernama unik;
//! hanya uji seed yang memakai nama tetap (`seed-*`).

use std::io;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use poolrouter_cli::{GalatCli, Konteks, PembacaPassword, Perintah, jalankan};
use poolrouter_core::admin::TokenSesi;
use poolrouter_core::admin::kelola_pengguna::{
    self as kelola, GalatKelola, Jejak, Pemanggil, PemberianPeran, Rujukan, SEED_ADMIN_AUDITOR,
    SEED_AUDITOR, SEED_CLIENT_OWNER, SEED_OPERATOR, SEED_PENYETUJU, SEED_PLATFORM_ADMIN,
};
use poolrouter_core::admin::seed_dukcapil::{
    SEED_DOWNSTREAM, SEED_ENDPOINT, SEED_PROVIDER, SEED_UPSTREAM,
};
use poolrouter_core::admin::sesi_store::SesiStore;
use poolrouter_core::audit::{Alasan, Peran};
use poolrouter_core::config::Environment;
use secrecy::SecretString;
use sqlx::PgPool;
use tokio::sync::Barrier;
use uuid::Uuid;
use zeroize::Zeroizing;

const NILAI_UJI: &str = "nilai-uji-sintetis-qx-01";
const ISSUER_UJI: &str = "https://sso.example.test/";
const ALASAN: &str = "SPTJM-UJI-001 penugasan sintetis ARC-55";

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

struct Uji {
    admin: PgPool,
    su: PgPool,
    sekarang: DateTime<Utc>,
}

impl Uji {
    async fn baru() -> Self {
        Self {
            admin: pool("POOLROUTER_TEST_DATABASE_URL").await,
            su: pool("POOLROUTER_TEST_DATABASE_URL_SU").await,
            sekarang: Utc::now(),
        }
    }

    fn konteks(&self, env: Environment, seed: Option<&str>) -> Konteks {
        Konteks {
            pool: self.admin.clone(),
            env,
            seed_password: seed.map(|s| SecretString::from(s.to_owned())),
            oidc_issuer: Some(ISSUER_UJI.to_owned()),
            sekarang: self.sekarang,
        }
    }

    async fn jalankan(&self, p: Perintah) -> Result<String, GalatCli> {
        self.jalankan_di(Environment::Ci, None, p).await
    }

    async fn jalankan_di(
        &self,
        env: Environment,
        seed: Option<&str>,
        p: Perintah,
    ) -> Result<String, GalatCli> {
        let mut out = Vec::new();
        jalankan(p, &self.konteks(env, seed), &mut PasswordSintetis, &mut out).await?;
        Ok(String::from_utf8(out).unwrap())
    }

    /// Fixture: pengguna sintetis dengan peran tertentu, ditulis langsung sebagai `pr_admin_api`.
    async fn pengguna(&self, awalan: &str, peran: &[Peran], aktif: bool) -> (Uuid, String) {
        let id = Uuid::now_v7();
        let username = format!("{awalan}-{}", id.simple());
        sqlx::query(
            "INSERT INTO admin_user (pengguna_id, username, password_hash, aktif) \
             VALUES ($1, $2, 'x', $3)",
        )
        .bind(id)
        .bind(&username)
        .bind(aktif)
        .execute(&self.admin)
        .await
        .unwrap();
        for p in peran {
            sqlx::query(
                "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh) VALUES ($1, $2, $1)",
            )
            .bind(id)
            .bind(p.as_str())
            .execute(&self.admin)
            .await
            .unwrap();
        }
        (id, username)
    }

    async fn sesi(&self, pengguna: Uuid) {
        SesiStore::baru(self.admin.clone())
            .terbitkan(
                pengguna,
                &TokenSesi::baru().hash(),
                Some("uji-cli"),
                self.sekarang,
            )
            .await
            .unwrap();
    }

    async fn jumlah_sesi(&self, pengguna: Uuid) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM admin_session WHERE pengguna_id = $1")
            .bind(pengguna)
            .fetch_one(&self.su)
            .await
            .unwrap()
    }

    async fn jumlah_ubah_peran(&self, target: Uuid) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM audit_akses WHERE aksi = 'ubah_peran' \
             AND filter_kueri->>'target_pengguna_id' = $1::text",
        )
        .bind(target)
        .fetch_one(&self.su)
        .await
        .unwrap()
    }

    async fn jumlah_konfigurasi(&self, target: Uuid) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM audit_konfigurasi WHERE entitas_jenis = 'admin_user' AND entitas_id = $1",
        )
        .bind(target)
        .fetch_one(&self.su)
        .await
        .unwrap()
    }

    async fn peran(&self, username: &str) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT p.peran FROM admin_user_peran p JOIN admin_user u USING (pengguna_id) \
             WHERE u.username = $1 AND p.dicabut_at IS NULL ORDER BY p.peran",
        )
        .bind(username)
        .fetch_all(&self.su)
        .await
        .unwrap()
    }

    /// Basis data uji dipakai bersama, jadi platform_admin aktif milik uji lain ikut terhitung oleh
    /// penjaga. Nonaktifkan semuanya kecuali `tetap`; kembalikan id-nya untuk [`Self::pulihkan`].
    async fn sisakan_admin(&self, tetap: &[Uuid]) -> Vec<Uuid> {
        sqlx::query_scalar(
            "UPDATE admin_user u SET aktif = false \
             WHERE u.aktif AND u.pengguna_id <> ALL($1) AND EXISTS ( \
               SELECT 1 FROM admin_user_peran p WHERE p.pengguna_id = u.pengguna_id \
                 AND p.peran = 'platform_admin' AND p.dicabut_at IS NULL \
                 AND (p.berlaku_sampai IS NULL OR p.berlaku_sampai > now())) \
             RETURNING u.pengguna_id",
        )
        .bind(tetap)
        .fetch_all(&self.su)
        .await
        .unwrap()
    }

    async fn pulihkan(&self, ids: &[Uuid]) {
        sqlx::query("UPDATE admin_user SET aktif = true WHERE pengguna_id = ANY($1)")
            .bind(ids)
            .execute(&self.su)
            .await
            .unwrap();
    }

    async fn id(&self, username: &str) -> Uuid {
        sqlx::query_scalar("SELECT pengguna_id FROM admin_user WHERE username = $1")
            .bind(username)
            .fetch_one(&self.su)
            .await
            .unwrap()
    }
}

fn alasan() -> Alasan {
    Alasan::baru(ALASAN).unwrap()
}

/// Pelaku CLI `oleh` dengan jejak CLI dan jam sekarang.
fn pemanggil<'a>(oleh: &'a str, jejak: &'a Jejak) -> Pemanggil<'a> {
    Pemanggil {
        oleh: Rujukan::Username(oleh),
        jejak,
        sekarang: Utc::now(),
    }
}

fn buat(username: &str, oleh: &str) -> Perintah {
    Perintah::PenggunaBuat {
        username: username.to_owned(),
        client: None,
        oleh: oleh.to_owned(),
        alasan: alasan(),
    }
}

fn beri(username: &str, peran: Peran, oleh: &str) -> Perintah {
    Perintah::PeranBeri {
        username: username.to_owned(),
        peran,
        oleh: oleh.to_owned(),
        alasan: alasan(),
        berlaku_sampai: None,
    }
}

#[tokio::test]
#[ignore]
async fn buat_pengguna_hanya_oleh_platform_admin_aktif() {
    let u = Uji::baru().await;
    let (_, admin) = u.pengguna("pa", &[Peran::PlatformAdmin], true).await;
    let (_, admin_mati) = u.pengguna("pa-mati", &[Peran::PlatformAdmin], false).await;
    let (_, pemilik) = u.pengguna("co-bukan-admin", &[], true).await;

    let baru = format!("op-{}", Uuid::now_v7().simple());
    let teks = u.jalankan(buat(&baru, &admin)).await.unwrap();
    assert!(teks.contains(&baru) && !teks.contains(NILAI_UJI));
    let id = u.id(&baru).await;
    assert_eq!(
        u.jumlah_konfigurasi(id).await,
        1,
        "satu audit_konfigurasi buat"
    );
    let hash: String =
        sqlx::query_scalar("SELECT password_hash FROM admin_user WHERE pengguna_id = $1")
            .bind(id)
            .fetch_one(&u.su)
            .await
            .unwrap();
    assert!(hash.starts_with("$argon2id$"));
    let tercatat: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_konfigurasi WHERE entitas_id = $1 \
         AND (nilai_baru::text LIKE '%argon2%' OR nilai_baru::text LIKE $2)",
    )
    .bind(id)
    .bind(format!("%{NILAI_UJI}%"))
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(tercatat, 0, "hash dan password tidak boleh masuk audit");

    let lain = format!("op-{}", Uuid::now_v7().simple());
    let e = u.jalankan(buat(&lain, &admin_mati)).await.unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::PelakuTidakAktif(_))),
        "{e}"
    );
    let e = u.jalankan(buat(&lain, &pemilik)).await.unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::PelakuBukanAdmin(_))),
        "{e}"
    );
    let e = u
        .jalankan(buat(&lain, "tidak-ada-orangnya"))
        .await
        .unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::PelakuTidakAda(_))),
        "{e}"
    );
    let e = u.jalankan(buat(&baru, &admin)).await.unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::UsernameDipakai(_))),
        "{e}"
    );
    let ada: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM admin_user WHERE username = $1)")
            .bind(&lain)
            .fetch_one(&u.su)
            .await
            .unwrap();
    assert!(!ada, "penolakan tidak boleh meninggalkan pengguna");
}

#[tokio::test]
#[ignore]
async fn self_grant_of_auditor_without_approver_is_accepted_and_recorded() {
    // ADR-0012: no approver, and no ban on granting a role to oneself.
    let u = Uji::baru().await;
    let (id, admin) = u.pengguna("pa", &[Peran::PlatformAdmin], true).await;
    u.sesi(id).await;

    u.jalankan(beri(&admin, Peran::Auditor, &admin))
        .await
        .unwrap();
    assert_eq!(
        u.peran(&admin).await,
        vec!["auditor".to_owned(), "platform_admin".to_owned()]
    );
    assert_eq!(
        u.jumlah_ubah_peran(id).await,
        1,
        "exactly one ubah_peran row"
    );
    assert_eq!(
        u.jumlah_konfigurasi(id).await,
        1,
        "one audit_konfigurasi row"
    );
    assert_eq!(
        u.jumlah_sesi(id).await,
        0,
        "the grantee's sessions are revoked"
    );
    let (diajukan, disetujui): (Uuid, Option<Uuid>) = sqlx::query_as(
        "SELECT diajukan_oleh, disetujui_oleh FROM admin_user_peran \
         WHERE pengguna_id = $1 AND peran = 'auditor'",
    )
    .bind(id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(diajukan, id);
    assert_eq!(disetujui, None, "disetujui_oleh is always NULL");
    let alasan_audit: Option<String> = sqlx::query_scalar(
        "SELECT alasan FROM audit_akses WHERE aksi = 'ubah_peran' \
         AND filter_kueri->>'target_pengguna_id' = $1::text",
    )
    .bind(id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(
        alasan_audit.as_deref(),
        Some(ALASAN),
        "the reason is still recorded"
    );
}

#[tokio::test]
#[ignore]
async fn beri_dan_cabut_peran_menulis_satu_ubah_peran_dan_mencabut_sesi() {
    let u = Uji::baru().await;
    let (_, admin) = u.pengguna("pa", &[Peran::PlatformAdmin], true).await;
    let (target, nama) = u.pengguna("calon-auditor", &[], true).await;
    u.sesi(target).await;
    u.sesi(target).await;
    assert_eq!(u.jumlah_sesi(target).await, 2);

    u.jalankan(beri(&nama, Peran::Auditor, &admin))
        .await
        .unwrap();
    assert_eq!(u.peran(&nama).await, vec!["auditor".to_owned()]);
    assert_eq!(
        u.jumlah_ubah_peran(target).await,
        1,
        "tepat satu ubah_peran"
    );
    assert_eq!(u.jumlah_sesi(target).await, 0, "semua sesi target dicabut");
    let (pelaku, peran_pelaku, sumber_ip, sesi): (Uuid, String, String, String) = sqlx::query_as(
        "SELECT a.pengguna_id, a.peran, a.sumber_ip, a.sesi_id FROM audit_akses a \
         WHERE a.aksi = 'ubah_peran' AND a.filter_kueri->>'target_pengguna_id' = $1::text",
    )
    .bind(target)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(pelaku, u.id(&admin).await);
    assert_eq!(peran_pelaku, "platform_admin");
    assert_eq!((sumber_ip.as_str(), sesi.as_str()), ("cli", "cli"));

    u.sesi(target).await;
    u.jalankan(Perintah::PeranCabut {
        username: nama.clone(),
        peran: Peran::Auditor,
        oleh: admin.clone(),
        alasan: alasan(),
    })
    .await
    .unwrap();
    assert!(u.peran(&nama).await.is_empty());
    assert_eq!(u.jumlah_ubah_peran(target).await, 2);
    assert_eq!(u.jumlah_sesi(target).await, 0);

    // A revoked role can be granted again (the same row is updated). A legacy approver from old data
    // does not survive: disetujui_oleh goes back to NULL.
    sqlx::query(
        "UPDATE admin_user_peran SET disetujui_oleh = diajukan_oleh \
         WHERE pengguna_id = $1 AND peran = 'auditor'",
    )
    .bind(target)
    .execute(&u.su)
    .await
    .unwrap();
    u.jalankan(beri(&nama, Peran::Auditor, &admin))
        .await
        .unwrap();
    assert_eq!(u.peran(&nama).await, vec!["auditor".to_owned()]);
    let disetujui: Option<Uuid> = sqlx::query_scalar(
        "SELECT disetujui_oleh FROM admin_user_peran WHERE pengguna_id = $1 AND peran = 'auditor'",
    )
    .bind(target)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(disetujui, None);
}

#[tokio::test]
#[ignore]
async fn nonaktifkan_mencabut_sesi_dan_aktifkan_kembali() {
    let u = Uji::baru().await;
    let (_, admin) = u.pengguna("pa", &[Peran::PlatformAdmin], true).await;
    let (target, nama) = u.pengguna("staf", &[], true).await;
    u.sesi(target).await;

    u.jalankan(Perintah::PenggunaUbahAktif {
        username: nama.clone(),
        aktif: false,
        oleh: admin.clone(),
        alasan: alasan(),
    })
    .await
    .unwrap();
    let aktif: bool = sqlx::query_scalar("SELECT aktif FROM admin_user WHERE pengguna_id = $1")
        .bind(target)
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert!(!aktif);
    assert_eq!(u.jumlah_sesi(target).await, 0);
    assert_eq!(u.jumlah_ubah_peran(target).await, 1);
    assert_eq!(u.jumlah_konfigurasi(target).await, 1);

    // Pengguna nonaktif tidak bisa menjadi pelaku.
    let e = u
        .jalankan(buat(&format!("x-{}", Uuid::now_v7().simple()), &nama))
        .await
        .unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::PelakuTidakAktif(_))),
        "{e}"
    );

    u.jalankan(Perintah::PenggunaUbahAktif {
        username: nama.clone(),
        aktif: true,
        oleh: admin.clone(),
        alasan: alasan(),
    })
    .await
    .unwrap();
    assert_eq!(u.jumlah_ubah_peran(target).await, 2);

    let daftar = u.jalankan(Perintah::Daftar).await.unwrap();
    let baris = daftar
        .lines()
        .find(|l| l.starts_with(&format!("{nama}\t")))
        .expect("pengguna ada di daftar");
    assert!(baris.contains("\tya\t"));
    assert!(!daftar.contains("argon2"), "daftar tanpa hash");
}

#[tokio::test]
#[ignore]
async fn auditor_berlaku_sampai_wajib_di_poc() {
    let u = Uji::baru().await;
    let (_, admin) = u.pengguna("pa", &[Peran::PlatformAdmin], true).await;
    let (_, nama) = u.pengguna("auditor-poc", &[], true).await;

    let e = u
        .jalankan_di(Environment::Poc, None, beri(&nama, Peran::Auditor, &admin))
        .await
        .unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::BerlakuSampaiWajib)),
        "{e}"
    );

    let mut p = beri(&nama, Peran::Auditor, &admin);
    if let Perintah::PeranBeri { berlaku_sampai, .. } = &mut p {
        *berlaku_sampai = Some(u.sekarang + Duration::days(30));
    }
    u.jalankan_di(Environment::Poc, None, p).await.unwrap();
    assert_eq!(u.peran(&nama).await, vec!["auditor".to_owned()]);
}

async fn hitung_semua(u: &Uji) -> (i64, i64, i64, i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM admin_user), (SELECT count(*) FROM admin_user_peran), \
                (SELECT count(*) FROM client), (SELECT count(*) FROM audit_akses), \
                (SELECT count(*) FROM audit_konfigurasi)",
    )
    .fetch_one(&u.su)
    .await
    .unwrap()
}

#[tokio::test]
#[ignore]
async fn seed_pengguna_hanya_dev_ci_dan_idempoten() {
    let u = Uji::baru().await;

    // Di luar dev/ci: keluar non-nol tanpa perubahan, walau password seed tersedia.
    let awal = hitung_semua(&u).await;
    for env in [Environment::Staging, Environment::Poc, Environment::Prod] {
        let e = u
            .jalankan_di(env, Some(NILAI_UJI), Perintah::SeedPengguna)
            .await
            .unwrap_err();
        assert!(
            matches!(e, GalatCli::Kelola(GalatKelola::SeedDitolak)),
            "{e}"
        );
        assert_ne!(e.kode_keluar(), 0);
    }
    let e = u
        .jalankan_di(Environment::Ci, None, Perintah::SeedPengguna)
        .await
        .unwrap_err();
    assert!(matches!(e, GalatCli::SeedPasswordHilang), "{e}");
    assert_eq!(
        hitung_semua(&u).await,
        awal,
        "penolakan seed tanpa perubahan"
    );

    let teks = u
        .jalankan_di(Environment::Ci, Some(NILAI_UJI), Perintah::SeedPengguna)
        .await
        .unwrap();
    assert!(!teks.contains(NILAI_UJI));
    let setelah_pertama = hitung_semua(&u).await;
    assert_eq!(setelah_pertama.0 - awal.0, 6, "enam pengguna seed");

    for (username, peran) in [
        (SEED_PLATFORM_ADMIN, vec!["platform_admin"]),
        (SEED_PENYETUJU, vec!["platform_admin"]),
        (SEED_OPERATOR, vec!["operator"]),
        (SEED_AUDITOR, vec!["auditor"]),
        (SEED_CLIENT_OWNER, vec!["client_owner"]),
        (SEED_ADMIN_AUDITOR, vec!["auditor", "platform_admin"]),
    ] {
        assert_eq!(u.peran(username).await, peran, "peran {username}");
    }
    // ADR-0012: the seed no longer wires an approver; disetujui_oleh stays NULL.
    let dengan_penyetuju: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM admin_user_peran p JOIN admin_user u USING (pengguna_id) \
         WHERE u.username LIKE 'seed-%' AND p.disetujui_oleh IS NOT NULL",
    )
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(dengan_penyetuju, 0, "seeded roles have no approver");
    let client: Option<Uuid> =
        sqlx::query_scalar("SELECT client_id FROM admin_user WHERE username = $1")
            .bind(SEED_CLIENT_OWNER)
            .fetch_one(&u.su)
            .await
            .unwrap();
    assert!(
        client.is_some(),
        "client owner seed terikat client sintetis"
    );

    // Jalan kedua (juga di dev): tidak ada baris tambahan di tabel mana pun.
    let teks = u
        .jalankan_di(Environment::Dev, Some(NILAI_UJI), Perintah::SeedPengguna)
        .await
        .unwrap();
    assert!(
        teks.contains("0 pengguna baru, 0 peran baru, 0 client baru"),
        "{teks}"
    );
    assert_eq!(hitung_semua(&u).await, setelah_pertama);
}

/// Seed hanya membuat yang belum ada. Pengguna seed yang sengaja dinonaktifkan (mis. lewat
/// `pengguna nonaktifkan`) tidak boleh dipakai ulang diam-diam, dan tidak diaktifkan kembali: seed
/// ditolak tanpa perubahan apa pun. Namanya diurutkan sesudah uji seed lain (lihat catatan di bawah).
#[tokio::test]
#[ignore]
async fn seed_pengguna_menolak_pengguna_seed_nonaktif() {
    let u = Uji::baru().await;
    u.jalankan_di(Environment::Ci, Some(NILAI_UJI), Perintah::SeedPengguna)
        .await
        .unwrap();

    for username in [
        SEED_PLATFORM_ADMIN,
        SEED_PENYETUJU,
        SEED_OPERATOR,
        SEED_AUDITOR,
        SEED_CLIENT_OWNER,
        SEED_ADMIN_AUDITOR,
    ] {
        let set_aktif = |aktif: bool| {
            sqlx::query("UPDATE admin_user SET aktif = $2 WHERE username = $1")
                .bind(username)
                .bind(aktif)
                .execute(&u.su)
        };
        set_aktif(false).await.unwrap();
        let sebelum = hitung_semua(&u).await;
        let hasil = u
            .jalankan_di(Environment::Ci, Some(NILAI_UJI), Perintah::SeedPengguna)
            .await;
        let setelah = hitung_semua(&u).await;
        let aktif: bool = sqlx::query_scalar("SELECT aktif FROM admin_user WHERE username = $1")
            .bind(username)
            .fetch_one(&u.su)
            .await
            .unwrap();
        // Pulihkan dulu supaya kegagalan di bawah tidak merusak uji lain.
        set_aktif(true).await.unwrap();

        let e = hasil.expect_err(username);
        assert!(
            matches!(&e, GalatCli::Kelola(GalatKelola::SeedNonaktif(n)) if n == username),
            "{username}: {e}"
        );
        assert_ne!(e.kode_keluar(), 0);
        assert!(
            !aktif,
            "{username} tidak boleh diaktifkan kembali oleh seed"
        );
        assert_eq!(setelah, sebelum, "{username}: penolakan tanpa perubahan");
    }

    // Setelah dipulihkan, seed kembali idempoten.
    let teks = u
        .jalankan_di(Environment::Ci, Some(NILAI_UJI), Perintah::SeedPengguna)
        .await
        .unwrap();
    assert!(teks.contains("0 pengguna baru, 0 peran baru"), "{teks}");
}

/// AC-41: peran yang diberikan seed ke pengguna seed yang SUDAH ada mencabut sesinya, seperti
/// `peran beri`. Seed tanpa pemberian baru tidak menyentuh sesi siapa pun. Namanya diurutkan sesudah
/// `seed_pengguna_hanya_dev_ci_dan_idempoten` (uji itu menghitung pengguna seed dari nol).
#[tokio::test]
#[ignore]
async fn seed_pengguna_mencabut_sesi_pengguna_seed_yang_diberi_peran_ulang() {
    let u = Uji::baru().await;
    u.jalankan_di(Environment::Ci, Some(NILAI_UJI), Perintah::SeedPengguna)
        .await
        .unwrap();
    let operator = u.id(SEED_OPERATOR).await;
    let auditor = u.id(SEED_AUDITOR).await;
    u.sesi(operator).await;
    u.sesi(operator).await;
    u.sesi(auditor).await;

    // Seed tanpa pemberian baru: semua sesi utuh.
    let teks = u
        .jalankan_di(Environment::Ci, Some(NILAI_UJI), Perintah::SeedPengguna)
        .await
        .unwrap();
    assert!(teks.contains("0 pengguna baru, 0 peran baru"), "{teks}");
    assert_eq!(u.jumlah_sesi(operator).await, 2);
    assert_eq!(u.jumlah_sesi(auditor).await, 1);

    // Peran operator seed dicabut di luar seed; seed memberikannya lagi ke pengguna yang sudah ada.
    sqlx::query(
        "UPDATE admin_user_peran SET dicabut_at = now() WHERE pengguna_id = $1 AND peran = 'operator'",
    )
    .bind(operator)
    .execute(&u.su)
    .await
    .unwrap();
    let sebelum = u.jumlah_ubah_peran(operator).await;
    let teks = u
        .jalankan_di(Environment::Ci, Some(NILAI_UJI), Perintah::SeedPengguna)
        .await
        .unwrap();
    assert!(teks.contains("0 pengguna baru, 1 peran baru"), "{teks}");
    assert_eq!(u.peran(SEED_OPERATOR).await, vec!["operator".to_owned()]);
    assert_eq!(
        u.jumlah_sesi(operator).await,
        0,
        "sesi pengguna yang diberi peran ulang dicabut"
    );
    assert_eq!(
        u.jumlah_sesi(auditor).await,
        1,
        "pengguna lain tidak disentuh"
    );
    assert_eq!(u.jumlah_ubah_peran(operator).await, sebelum + 1);
    let dicabut: String = sqlx::query_scalar(
        "SELECT filter_kueri->'rincian'->>'sesi_dicabut' FROM audit_akses \
         WHERE aksi = 'ubah_peran' AND filter_kueri->>'target_pengguna_id' = $1::text \
         ORDER BY terjadi_at DESC LIMIT 1",
    )
    .bind(operator)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(dicabut, "2", "audit mencatat jumlah sesi yang dicabut");
}

fn cabut_admin(username: &str, oleh: &str) -> Perintah {
    Perintah::PeranCabut {
        username: username.to_owned(),
        peran: Peran::PlatformAdmin,
        oleh: oleh.to_owned(),
        alasan: alasan(),
    }
}

#[tokio::test]
#[ignore]
async fn platform_admin_aktif_terakhir_tidak_bisa_dicabut_perannya() {
    let u = Uji::baru().await;
    let (a, nama_a) = u
        .pengguna("pa-terakhir", &[Peran::PlatformAdmin], true)
        .await;
    let (b, nama_b) = u.pengguna("pa-lain", &[Peran::PlatformAdmin], true).await;
    let dinonaktifkan = u.sisakan_admin(&[a, b]).await;
    u.sesi(b).await;

    // Hasil dikumpulkan dulu supaya admin uji lain dipulihkan sebelum assert apa pun.
    let r_dua_admin = u.jalankan(cabut_admin(&nama_a, &nama_a)).await;
    let peran_a = u.peran(&nama_a).await;
    let r_terakhir = u.jalankan(cabut_admin(&nama_b, &nama_b)).await;
    let peran_b = u.peran(&nama_b).await;
    let sesi_b = u.jumlah_sesi(b).await;
    let audit_b = u.jumlah_ubah_peran(b).await;
    u.pulihkan(&dinonaktifkan).await;

    r_dua_admin.expect("masih ada admin lain: pencabutan peran sendiri boleh");
    assert!(peran_a.is_empty());
    let e = r_terakhir.unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::AdminTerakhir(_))),
        "{e}"
    );
    assert!(
        e.to_string().contains("platform_admin aktif terakhir"),
        "{e}"
    );
    assert_ne!(e.kode_keluar(), 0);
    assert_eq!(peran_b, vec!["platform_admin".to_owned()], "peran utuh");
    assert_eq!(sesi_b, 1, "sesi tidak dicabut oleh operasi yang ditolak");
    assert_eq!(audit_b, 0, "penolakan tidak menulis audit");
}

/// Penjaga admin terakhir hanya menghitung platform_admin lain yang perannya tidak kedaluwarsa: baris
/// dengan `berlaku_sampai` (bisa ada dari SQL langsung atau dari data lama) bisa lenyap tanpa ada yang
/// menjalankan perintah, lalu sistem tanpa admin.
#[tokio::test]
#[ignore]
async fn admin_dengan_peran_yang_bisa_kedaluwarsa_tidak_menyelamatkan_penjaga_admin_terakhir() {
    let u = Uji::baru().await;
    let (a, nama_a) = u.pengguna("pa-tetap", &[Peran::PlatformAdmin], true).await;
    let (b, nama_b) = u.pengguna("pa-fana", &[], true).await;
    sqlx::query(
        "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, berlaku_sampai) \
         VALUES ($1, 'platform_admin', $1, now() + interval '30 days')",
    )
    .bind(b)
    .execute(&u.admin)
    .await
    .unwrap();
    let dinonaktifkan = u.sisakan_admin(&[a, b]).await;

    // B (still effective today) revokes A, the only admin whose grant does not expire.
    let hasil = u.jalankan(cabut_admin(&nama_a, &nama_b)).await;
    let peran_a = u.peran(&nama_a).await;
    u.pulihkan(&dinonaktifkan).await;

    let e = hasil.unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::AdminTerakhir(_))),
        "{e}"
    );
    assert_eq!(peran_a, vec!["platform_admin".to_owned()], "peran A utuh");
}

/// `peran beri platform_admin --berlaku-sampai` is refused: the grant must not expire, or the
/// last-admin guard could not rely on it. Nothing is written.
#[tokio::test]
#[ignore]
async fn peran_platform_admin_dengan_berlaku_sampai_ditolak() {
    let u = Uji::baru().await;
    let (_, admin) = u.pengguna("pa", &[Peran::PlatformAdmin], true).await;
    let (target_id, nama) = u.pengguna("tgt-fana", &[], true).await;
    let mut p = beri(&nama, Peran::PlatformAdmin, &admin);
    if let Perintah::PeranBeri { berlaku_sampai, .. } = &mut p {
        *berlaku_sampai = Some(u.sekarang + Duration::days(30));
    }
    let e = u.jalankan(p).await.unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::BerlakuSampaiDilarang)),
        "{e}"
    );
    assert!(u.peran(&nama).await.is_empty());
    assert_eq!(u.jumlah_ubah_peran(target_id).await, 0);
}

/// `pengguna buat` takes only `[a-z0-9._-]{3,100}`, like the API.
#[tokio::test]
#[ignore]
async fn pengguna_buat_menolak_username_di_luar_alfabet_aman() {
    let u = Uji::baru().await;
    let (_, admin) = u.pengguna("pa", &[Peran::PlatformAdmin], true).await;
    for salah in [
        "ada spasi",
        "Besar",
        "k\u{0430}t",
        "kon\u{0007}trol",
        "a@b.test",
        "ab",
    ] {
        let e = u.jalankan(buat(salah, &admin)).await.unwrap_err();
        assert!(
            matches!(e, GalatCli::Kelola(GalatKelola::UsernameTidakValid)),
            "{salah:?}: {e}"
        );
    }
    let sah = format!("ops.admin-1.{}", Uuid::now_v7().simple());
    u.jalankan(buat(&sah, &admin)).await.unwrap();
}

/// Dua platform_admin saling menonaktifkan pada waktu yang sama: masing-masing melihat admin lain
/// masih aktif, jadi tanpa serialisasi keduanya lolos dan sistem terkunci. Beberapa putaran dengan
/// pasangan baru karena balapan ini tidak bisa dipaksa tanpa kait di dalam transaksi.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn dua_penonaktifan_bersamaan_tidak_mengunci_sistem() {
    let u = Uji::baru().await;
    let mut dinonaktifkan = Vec::new();
    let mut putaran = Vec::new();
    for _ in 0..16 {
        let (a, nama_a) = u.pengguna("pa-balap", &[Peran::PlatformAdmin], true).await;
        let (b, nama_b) = u.pengguna("pa-balap", &[Peran::PlatformAdmin], true).await;
        dinonaktifkan.extend(u.sisakan_admin(&[a, b]).await);
        let gerbang = Arc::new(Barrier::new(2));
        let nonaktifkan = |target: String, oleh: String| {
            let (pool, gerbang) = (u.admin.clone(), gerbang.clone());
            tokio::spawn(async move {
                gerbang.wait().await;
                let jejak = Jejak::cli();
                kelola::ubah_aktif(
                    &pool,
                    &pemanggil(&oleh, &jejak),
                    Rujukan::Username(&target),
                    false,
                    &alasan(),
                )
                .await
            })
        };
        let t1 = nonaktifkan(nama_b.clone(), nama_a.clone());
        let t2 = nonaktifkan(nama_a.clone(), nama_b.clone());
        let (r1, r2) = (t1.await.unwrap(), t2.await.unwrap());
        let aktif: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM admin_user WHERE pengguna_id = ANY($1) AND aktif",
        )
        .bind(vec![a, b])
        .fetch_one(&u.su)
        .await
        .unwrap();
        putaran.push((r1, r2, aktif));
    }
    u.pulihkan(&dinonaktifkan).await;

    for (i, (r1, r2, aktif)) in putaran.into_iter().enumerate() {
        assert_eq!(
            [r1.is_ok(), r2.is_ok()].iter().filter(|b| **b).count(),
            1,
            "putaran {i}: tepat satu berhasil ({r1:?} / {r2:?})"
        );
        assert_eq!(aktif, 1, "putaran {i}: tepat satu admin tetap aktif");
        let ditolak = r1.err().or(r2.err()).unwrap();
        assert!(
            matches!(
                ditolak,
                GalatKelola::PelakuTidakAktif(_) | GalatKelola::AdminTerakhir(_)
            ),
            "putaran {i}: {ditolak}"
        );
    }
}

/// Dua platform_admin mencabut peran platform_admin miliknya sendiri pada waktu yang sama. Pelaku
/// tetap aktif di jalur ini, jadi hanya `jaga_admin_terakhir` di bawah kunci yang bisa menolak
/// salah satunya; tanpa serialisasi keduanya melihat admin lain masih berperan dan sama-sama lolos.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn dua_pencabutan_peran_bersamaan_tidak_mengunci_sistem() {
    let u = Uji::baru().await;
    let mut dinonaktifkan = Vec::new();
    let mut putaran = Vec::new();
    for _ in 0..16 {
        let (a, nama_a) = u.pengguna("pa-cabut", &[Peran::PlatformAdmin], true).await;
        let (b, nama_b) = u.pengguna("pa-cabut", &[Peran::PlatformAdmin], true).await;
        dinonaktifkan.extend(u.sisakan_admin(&[a, b]).await);
        let gerbang = Arc::new(Barrier::new(2));
        let cabut = |nama: String| {
            let (pool, gerbang) = (u.admin.clone(), gerbang.clone());
            tokio::spawn(async move {
                gerbang.wait().await;
                let jejak = Jejak::cli();
                kelola::cabut_peran(
                    &pool,
                    &pemanggil(&nama, &jejak),
                    Rujukan::Username(&nama),
                    Peran::PlatformAdmin,
                    &alasan(),
                )
                .await
            })
        };
        let t1 = cabut(nama_a.clone());
        let t2 = cabut(nama_b.clone());
        let (r1, r2) = (t1.await.unwrap(), t2.await.unwrap());
        let masih_berperan: i64 = sqlx::query_scalar(
            "SELECT count(DISTINCT pengguna_id) FROM admin_user_peran \
             WHERE pengguna_id = ANY($1) AND peran = 'platform_admin' AND dicabut_at IS NULL \
               AND (berlaku_sampai IS NULL OR berlaku_sampai > now())",
        )
        .bind(vec![a, b])
        .fetch_one(&u.su)
        .await
        .unwrap();
        putaran.push((r1, r2, masih_berperan));
    }
    u.pulihkan(&dinonaktifkan).await;

    for (i, (r1, r2, masih_berperan)) in putaran.into_iter().enumerate() {
        assert_eq!(
            [r1.is_ok(), r2.is_ok()].iter().filter(|b| **b).count(),
            1,
            "putaran {i}: tepat satu berhasil ({r1:?} / {r2:?})"
        );
        assert_eq!(
            masih_berperan, 1,
            "putaran {i}: tepat satu tetap platform_admin"
        );
        let ditolak = r1.err().or(r2.err()).unwrap();
        assert!(
            matches!(ditolak, GalatKelola::AdminTerakhir(_)),
            "putaran {i}: {ditolak}"
        );
    }
}

/// Pasang trigger yang menahan setiap tulis ke `tabel` untuk `target` selama 0,3 detik di dalam
/// transaksi, supaya dua perintah bersamaan pada target yang sama pasti tumpang tindih. Tanpa
/// penahan ini balapan hanya kebetulan terjadi. Trigger hanya menyala untuk `target` (uji lain di
/// basis data yang sama tidak terpengaruh) dan dilepas lewat [`Self::lepas`].
struct Penahan {
    tabel: &'static str,
    nama: String,
}

impl Penahan {
    async fn pasang(u: &Uji, tabel: &'static str, kejadian: &str, target: Uuid) -> Self {
        let nama = format!("uji_tahan_{}", Uuid::now_v7().simple());
        let baris = if kejadian == "UPDATE" { "OLD" } else { "NEW" };
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE FUNCTION {nama}() RETURNS trigger LANGUAGE plpgsql AS \
             $$ BEGIN PERFORM pg_sleep(0.3); RETURN NEW; END $$"
        )))
        .execute(&u.su)
        .await
        .unwrap();
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE TRIGGER {nama} BEFORE {kejadian} ON {tabel} FOR EACH ROW \
             WHEN ({baris}.pengguna_id = '{target}') EXECUTE FUNCTION {nama}()"
        )))
        .execute(&u.su)
        .await
        .unwrap();
        Self { tabel, nama }
    }

    async fn lepas(self, u: &Uji) {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP TRIGGER {} ON {}",
            self.nama, self.tabel
        )))
        .execute(&u.su)
        .await
        .unwrap();
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP FUNCTION {}()",
            self.nama
        )))
        .execute(&u.su)
        .await
        .unwrap();
    }
}

/// ARC-238 butir 3: dua `pengguna aktifkan` bersamaan pada target yang sama. Tanpa kunci baris
/// target, keduanya membaca `aktif = false` lalu sama-sama menulis, sehingga ada dua pasang baris
/// audit untuk satu perubahan. Dengan kunci, yang kedua menunggu lalu ditolak `StatusSama`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn dua_aktifkan_bersamaan_menulis_satu_audit() {
    let u = Uji::baru().await;
    let (_, admin) = u.pengguna("pa", &[Peran::PlatformAdmin], true).await;
    let (target, nama) = u.pengguna("staf-mati", &[], false).await;
    let tahan = Penahan::pasang(&u, "admin_user", "UPDATE", target).await;
    let gerbang = Arc::new(Barrier::new(2));
    let aktifkan = || {
        let (pool, gerbang) = (u.admin.clone(), gerbang.clone());
        let (nama, admin) = (nama.clone(), admin.clone());
        tokio::spawn(async move {
            gerbang.wait().await;
            let jejak = Jejak::cli();
            kelola::ubah_aktif(
                &pool,
                &pemanggil(&admin, &jejak),
                Rujukan::Username(&nama),
                true,
                &alasan(),
            )
            .await
        })
    };
    let (t1, t2) = (aktifkan(), aktifkan());
    let (r1, r2) = (t1.await.unwrap(), t2.await.unwrap());
    tahan.lepas(&u).await;

    assert_eq!(
        [r1.is_ok(), r2.is_ok()].iter().filter(|b| **b).count(),
        1,
        "tepat satu berhasil ({r1:?} / {r2:?})"
    );
    let ditolak = r1.err().or(r2.err()).unwrap();
    assert!(matches!(ditolak, GalatKelola::StatusSama(_)), "{ditolak}");
    assert_eq!(u.jumlah_ubah_peran(target).await, 1, "satu audit_akses");
    assert_eq!(
        u.jumlah_konfigurasi(target).await,
        1,
        "satu audit_konfigurasi"
    );
}

/// ARC-238 butir 3: dua `peran beri` yang sama bersamaan. Tanpa kunci baris target keduanya
/// melihat peran belum ada dan sama-sama menulis audit.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn dua_beri_peran_bersamaan_menulis_satu_audit() {
    let u = Uji::baru().await;
    let (_, admin) = u.pengguna("pa", &[Peran::PlatformAdmin], true).await;
    let (target, nama) = u.pengguna("calon-admin", &[], true).await;
    let tahan = Penahan::pasang(&u, "admin_user_peran", "INSERT", target).await;
    let gerbang = Arc::new(Barrier::new(2));
    let beri_admin = || {
        let (pool, gerbang) = (u.admin.clone(), gerbang.clone());
        let (nama, admin) = (nama.clone(), admin.clone());
        tokio::spawn(async move {
            gerbang.wait().await;
            let jejak = Jejak::cli();
            let p = PemberianPeran {
                target: Rujukan::Username(&nama),
                peran: Peran::PlatformAdmin,
                berlaku_sampai: None,
            };
            kelola::beri_peran(
                &pool,
                &pemanggil(&admin, &jejak),
                &p,
                &alasan(),
                Environment::Ci,
            )
            .await
        })
    };
    let (t1, t2) = (beri_admin(), beri_admin());
    let (r1, r2) = (t1.await.unwrap(), t2.await.unwrap());
    tahan.lepas(&u).await;

    assert_eq!(
        [r1.is_ok(), r2.is_ok()].iter().filter(|b| **b).count(),
        1,
        "tepat satu berhasil ({r1:?} / {r2:?})"
    );
    let ditolak = r1.err().or(r2.err()).unwrap();
    assert!(
        matches!(ditolak, GalatKelola::PeranSudahAda(_)),
        "{ditolak}"
    );
    assert_eq!(u.jumlah_ubah_peran(target).await, 1, "satu audit_akses");
    assert_eq!(
        u.jumlah_konfigurasi(target).await,
        1,
        "satu audit_konfigurasi"
    );
}

async fn hitung_rantai_dukcapil(u: &Uji) -> (i64, i64, i64, i64, i64, i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM provider), (SELECT count(*) FROM provider_config_versi), \
                (SELECT count(*) FROM upstream_pool), (SELECT count(*) FROM downstream_pool), \
                (SELECT count(*) FROM downstream_pool_rute), \
                (SELECT count(*) FROM downstream_endpoint), \
                (SELECT count(*) FROM audit_konfigurasi)",
    )
    .fetch_one(&u.su)
    .await
    .unwrap()
}

/// Namanya diurutkan sesudah `seed_pengguna_hanya_dev_ci_dan_idempoten` (uji berjalan menurut abjad
/// dengan `--test-threads=1`): uji itu menghitung pengguna seed dari nol, sedangkan uji ini
/// menjalankan `seed pengguna` sendiri karena `seed dukcapil` membutuhkannya.
#[tokio::test]
#[ignore]
async fn seed_pengguna_lalu_seed_dukcapil_hanya_dev_ci_dan_idempoten() {
    let u = Uji::baru().await;
    u.jalankan_di(Environment::Ci, Some(NILAI_UJI), Perintah::SeedPengguna)
        .await
        .unwrap();

    // Di luar dev/ci: ditolak tanpa perubahan di tabel mana pun.
    let awal = hitung_rantai_dukcapil(&u).await;
    for env in [Environment::Staging, Environment::Poc, Environment::Prod] {
        let e = u
            .jalankan_di(env, None, Perintah::SeedDukcapil)
            .await
            .unwrap_err();
        assert!(
            matches!(e, GalatCli::Kelola(GalatKelola::SeedDitolak)),
            "{e}"
        );
        assert_ne!(e.kode_keluar(), 0);
    }
    assert_eq!(hitung_rantai_dukcapil(&u).await, awal);

    let teks = u
        .jalankan_di(Environment::Ci, None, Perintah::SeedDukcapil)
        .await
        .unwrap();
    let pertama = hitung_rantai_dukcapil(&u).await;
    assert!(
        teks.contains(
            "1 provider baru, 1 upstream pool baru, 1 downstream pool baru, 1 endpoint baru"
        ),
        "{teks}"
    );
    // provider, versi provider, upstream, downstream, rute, endpoint, lima baris audit.
    assert_eq!(
        (
            pertama.0 - awal.0,
            pertama.1 - awal.1,
            pertama.2 - awal.2,
            pertama.3 - awal.3,
            pertama.4 - awal.4,
            pertama.5 - awal.5,
            pertama.6 - awal.6
        ),
        (1, 1, 1, 1, 1, 1, 4)
    );

    // Rantai utuh: endpoint aktif -> downstream pool -> rute -> upstream pool -> provider, dan
    // kedua penunjuk versi aktif menunjuk versi yang ada.
    let utuh: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM downstream_endpoint e \
         JOIN downstream_pool dp ON dp.downstream_pool_id = e.downstream_pool_id \
         JOIN downstream_pool_rute r ON r.downstream_pool_id = dp.downstream_pool_id \
         JOIN upstream_pool up ON up.upstream_pool_id = r.upstream_pool_id \
         JOIN provider p ON p.provider_id = up.provider_id AND p.provider_id = e.provider_id \
         JOIN provider_config_versi pv \
           ON pv.provider_id = p.provider_id AND pv.versi = p.config_versi_aktif \
         JOIN endpoint_config_versi ev \
           ON ev.downstream_endpoint_id = e.downstream_endpoint_id AND ev.versi = e.config_versi_aktif \
         WHERE e.nama = $1 AND e.aktif AND dp.nama = $2 AND up.nama = $3 AND p.nama = $4 AND p.aktif",
    )
    .bind(SEED_ENDPOINT)
    .bind(SEED_DOWNSTREAM)
    .bind(SEED_UPSTREAM)
    .bind(SEED_PROVIDER)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(utuh, 1, "rantai seed dukcapil utuh");

    // Item 4: pool seed punya jendela laju dan porsi sync, jadi dispatcher tidak melewatinya dan
    // `rate_limit_per_jam`/`porsi_sync_maks` terbaca sama dengan upsert admin.
    let (t_mikro, rate_admin, porsi, mentah): (Option<String>, Option<String>, f64, String) =
        sqlx::query_as(
            "SELECT parameter_dispatch #>> '{rate,tph,t_mikro}', \
                    parameter_dispatch #>> '{konfigurasi_admin,rate_limit_per_jam}', \
                    porsi_sync_maks::float8, parameter_dispatch::text \
               FROM upstream_pool WHERE nama = $1",
        )
        .bind(SEED_UPSTREAM)
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert_eq!(
        t_mikro.as_deref(),
        Some("1000000"),
        "pool seed harus punya jendela rate: {mentah}"
    );
    assert_eq!(rate_admin.as_deref(), Some("3600"));
    assert!((porsi - 0.2).abs() < 1e-9, "porsi_sync_maks {porsi}");

    // Jalan kedua: tidak ada baris tambahan, termasuk audit.
    let teks = u
        .jalankan_di(Environment::Dev, None, Perintah::SeedDukcapil)
        .await
        .unwrap();
    assert!(
        teks.contains(
            "0 provider baru, 0 upstream pool baru, 0 downstream pool baru, 0 endpoint baru"
        ),
        "{teks}"
    );
    assert_eq!(hitung_rantai_dukcapil(&u).await, pertama);
}

/// ADR-0011: `mfa reset` clears the target's MFA row, recovery codes and sessions in one transaction
/// and audits `reset_mfa` with the reason. It issues nothing, and refuses a non-admin actor, a
/// self-reset, an unknown target and a target without MFA, leaving no audit row.
#[tokio::test]
#[ignore]
async fn mfa_reset_menghapus_mfa_kode_dan_sesi_target_tanpa_menerbitkan_kode() {
    let u = Uji::baru().await;
    let (admin_id, admin) = u.pengguna("mfa-admin", &[Peran::PlatformAdmin], true).await;
    let (target_id, target) = u
        .pengguna("mfa-target", &[Peran::PlatformAdmin], true)
        .await;
    let alasan = Alasan::baru(ALASAN).unwrap();
    let perintah = |username: &str, oleh: &str| Perintah::MfaReset {
        username: username.to_owned(),
        oleh: oleh.to_owned(),
        alasan: alasan.clone(),
    };

    // The target has active TOTP, two recovery codes (one used) and two sessions; the actor has one.
    sqlx::query(
        "INSERT INTO pengguna_mfa (pengguna_id, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, status, dikonfirmasi_at) \
         VALUES ($1, '\\xaa', '\\xbb', '\\xcc', 'kek-1', 'aktif', now())",
    )
    .bind(target_id)
    .execute(&u.su)
    .await
    .unwrap();
    for dipakai in [false, true] {
        sqlx::query(
            "INSERT INTO kode_pemulihan_mfa (kode_id, pengguna_id, kode_hash, dipakai_at) \
             VALUES ($1, $2, '$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA', CASE WHEN $3 THEN now() END)",
        )
        .bind(Uuid::now_v7())
        .bind(target_id)
        .bind(dipakai)
        .execute(&u.su)
        .await
        .unwrap();
    }
    for (pengguna, awalan) in [(target_id, "11"), (target_id, "12"), (admin_id, "13")] {
        sqlx::query(
            "INSERT INTO admin_session (sesi_id, token_sha256, pengguna_id, kedaluwarsa_at) \
             VALUES ($1, decode(repeat($2, 32), 'hex'), $3, now() + interval '8 hours')",
        )
        .bind(Uuid::now_v7())
        .bind(awalan)
        .bind(pengguna)
        .execute(&u.su)
        .await
        .unwrap();
    }

    let teks = u.jalankan(perintah(&target, &admin)).await.unwrap();
    assert!(teks.contains(&target), "{teks}");
    assert!(
        !teks.to_lowercase().contains("kode pendaftaran"),
        "tidak ada kode yang diterbitkan: {teks}"
    );

    let hitung = |sql: &'static str, id: Uuid| {
        let su = u.su.clone();
        async move {
            sqlx::query_scalar::<_, i64>(sql)
                .bind(id)
                .fetch_one(&su)
                .await
                .unwrap()
        }
    };
    assert_eq!(
        hitung(
            "SELECT count(*) FROM pengguna_mfa WHERE pengguna_id = $1",
            target_id
        )
        .await,
        0
    );
    assert_eq!(
        hitung(
            "SELECT count(*) FROM kode_pemulihan_mfa WHERE pengguna_id = $1",
            target_id
        )
        .await,
        0
    );
    assert_eq!(
        hitung(
            "SELECT count(*) FROM admin_session WHERE pengguna_id = $1",
            target_id
        )
        .await,
        0
    );
    assert_eq!(
        hitung(
            "SELECT count(*) FROM admin_session WHERE pengguna_id = $1",
            admin_id
        )
        .await,
        1,
        "sesi pelaku utuh"
    );

    // One audit row: the actor, the target, the reason, the CLI source; no secret material.
    let (n, pelaku, peran, alasan_audit, sumber, filter): (
        i64,
        Uuid,
        String,
        String,
        String,
        String,
    ) = sqlx::query_as(
        "SELECT count(*) OVER (), pengguna_id, peran, alasan, sesi_id, filter_kueri::text \
               FROM audit_akses WHERE aksi = 'reset_mfa' AND target_pengguna_id = $1",
    )
    .bind(target_id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(n, 1);
    assert_eq!(
        (
            pelaku,
            peran.as_str(),
            alasan_audit.as_str(),
            sumber.as_str()
        ),
        (admin_id, "platform_admin", ALASAN, "cli")
    );
    assert!(
        filter.contains(&target) && !filter.contains("argon2"),
        "{filter}"
    );

    // Nothing left to reset: refused, and no second row.
    let e = u.jalankan(perintah(&target, &admin)).await.unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::MfaTidakAda(_))),
        "{e}"
    );
    // A pending enrolment is cleared too.
    sqlx::query(
        "INSERT INTO pengguna_mfa (pengguna_id, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, status) \
         VALUES ($1, '\\xaa', '\\xbb', '\\xcc', 'kek-1', 'menunggu_konfirmasi')",
    )
    .bind(target_id)
    .execute(&u.su)
    .await
    .unwrap();
    u.jalankan(perintah(&target, &admin)).await.unwrap();
    assert_eq!(
        hitung(
            "SELECT count(*) FROM pengguna_mfa WHERE pengguna_id = $1",
            target_id
        )
        .await,
        0
    );

    // Refusals: a non-admin actor, a self-reset, an unknown target.
    let (_, bukan_admin) = u.pengguna("mfa-biasa", &[], true).await;
    let e = u
        .jalankan(perintah(&target, &bukan_admin))
        .await
        .unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::PelakuBukanAdmin(_))),
        "{e}"
    );
    let e = u.jalankan(perintah(&admin, &admin)).await.unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::PelakuSamaDenganTarget)),
        "{e}"
    );
    let e = u
        .jalankan(perintah("tidak-ada-sama-sekali", &admin))
        .await
        .unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::TargetTidakAda(_))),
        "{e}"
    );
    let total = hitung(
        "SELECT count(*) FROM audit_akses WHERE aksi = 'reset_mfa' AND pengguna_id = $1",
        admin_id,
    )
    .await;
    assert_eq!(total, 2, "hanya dua reset sukses yang diaudit");
}

/// ADR-0011: `pengguna tautkan-sso` links one account to one identity and `lepas-sso` removes it,
/// each in one transaction with its audit row. The subject is in the link table only: never in the
/// audit row, the printed text or an error. Refused: a non-admin actor, an identity that belongs to
/// another account, an account that is already linked, a bad subject, a missing issuer, nothing to
/// unlink. No refusal leaves an audit row.
#[tokio::test]
#[ignore]
async fn tautkan_dan_lepas_sso_menulis_audit_tanpa_subjek() {
    let u = Uji::baru().await;
    let (admin_id, admin) = u.pengguna("sso-admin", &[Peran::PlatformAdmin], true).await;
    let (target_id, target) = u.pengguna("sso-target", &[Peran::Operator], true).await;
    let (lain_id, lain) = u.pengguna("sso-lain", &[Peran::Operator], true).await;
    let subjek = format!("sub-{}", Uuid::now_v7().simple());
    let tautkan = |username: &str, subjek: &str, oleh: &str| Perintah::PenggunaTautkanSso {
        username: username.to_owned(),
        subjek: subjek.to_owned(),
        oleh: oleh.to_owned(),
        alasan: alasan(),
    };
    let lepas = |username: &str, oleh: &str| Perintah::PenggunaLepasSso {
        username: username.to_owned(),
        oleh: oleh.to_owned(),
        alasan: alasan(),
    };
    let jumlah_audit = |aksi: &'static str, target: Uuid| {
        let su = u.su.clone();
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM audit_akses WHERE aksi = $1 AND target_pengguna_id = $2",
            )
            .bind(aksi)
            .bind(target)
            .fetch_one(&su)
            .await
            .unwrap()
        }
    };

    let teks = u.jalankan(tautkan(&target, &subjek, &admin)).await.unwrap();
    assert!(teks.contains(&target) && !teks.contains(&subjek), "{teks}");
    let (issuer, tersimpan, oleh): (String, String, Uuid) = sqlx::query_as(
        "SELECT issuer, subjek, ditautkan_oleh FROM admin_user_sso WHERE pengguna_id = $1",
    )
    .bind(target_id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(
        (issuer.as_str(), tersimpan.as_str(), oleh),
        (ISSUER_UJI, subjek.as_str(), admin_id)
    );
    // One audit row: the actor and target, the reason, the CLI source, and the subject nowhere.
    let (n, pelaku, peran, alasan_audit, sumber, filter): (
        i64,
        Uuid,
        String,
        String,
        String,
        String,
    ) = sqlx::query_as(
        "SELECT count(*) OVER (), pengguna_id, peran, alasan, sesi_id, filter_kueri::text \
             FROM audit_akses WHERE aksi = 'tautkan_sso' AND target_pengguna_id = $1",
    )
    .bind(target_id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(n, 1);
    assert_eq!(
        (
            pelaku,
            peran.as_str(),
            alasan_audit.as_str(),
            sumber.as_str()
        ),
        (admin_id, "platform_admin", ALASAN, "cli")
    );
    assert!(
        !filter.contains(&subjek) && filter.contains(&target),
        "{filter}"
    );

    // The identity belongs to the target now: another account may not take it.
    let e = u
        .jalankan(tautkan(&lain, &subjek, &admin))
        .await
        .unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::SsoIdentitasDipakai)),
        "{e}"
    );
    assert!(!e.to_string().contains(&subjek));
    // The target already has a link: one per account.
    let e = u
        .jalankan(tautkan(&target, "subjek-lain-tanpa-bentrok", &admin))
        .await
        .unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::SsoAkunSudahTertaut(_))),
        "{e}"
    );
    // A non-admin actor, bad subjects and a missing issuer.
    let (_, bukan_admin) = u.pengguna("sso-biasa", &[], true).await;
    let e = u
        .jalankan(tautkan(&lain, "subjek-x-1", &bukan_admin))
        .await
        .unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::PelakuBukanAdmin(_))),
        "{e}"
    );
    for salah in ["   ", "a\nb", &"x".repeat(256)] {
        let e = u.jalankan(tautkan(&lain, salah, &admin)).await.unwrap_err();
        assert!(
            matches!(e, GalatCli::Kelola(GalatKelola::SsoSubjekTidakValid)),
            "{e}"
        );
    }
    let mut tanpa_issuer = u.konteks(Environment::Ci, None);
    tanpa_issuer.oidc_issuer = None;
    let mut keluaran = Vec::new();
    let e = jalankan(
        tautkan(&lain, "subjek-y-1", &admin),
        &tanpa_issuer,
        &mut PasswordSintetis,
        &mut keluaran,
    )
    .await
    .unwrap_err();
    assert!(matches!(e, GalatCli::IssuerHilang), "{e}");
    assert_eq!(
        jumlah_audit("tautkan_sso", lain_id).await,
        0,
        "penolakan tidak diaudit"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM admin_user_sso WHERE pengguna_id = $1")
            .bind(lain_id)
            .fetch_one(&u.su)
            .await
            .unwrap(),
        0
    );

    // Unlink: the row goes, one audit row, and every session of the target ends (a compromised IdP
    // identity must not keep a session it already opened).
    u.sesi(target_id).await;
    u.jalankan(lepas(&target, &admin)).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM admin_user_sso WHERE pengguna_id = $1")
            .bind(target_id)
            .fetch_one(&u.su)
            .await
            .unwrap(),
        0
    );
    assert_eq!(jumlah_audit("lepas_sso", target_id).await, 1);
    assert_eq!(
        u.jumlah_sesi(target_id).await,
        0,
        "melepas tautan SSO mencabut semua sesi target"
    );
    let e = u.jalankan(lepas(&target, &admin)).await.unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::SsoTidakAda(_))),
        "{e}"
    );
    assert_eq!(jumlah_audit("lepas_sso", target_id).await, 1);
    // The identity is free again, for another account.
    u.jalankan(tautkan(&lain, &subjek, &admin)).await.unwrap();
}

/// `pengguna reset-password` (the emergency path): the typed password replaces the hash, the account
/// owes a change at the next login, every session of the target goes, one `audit_konfigurasi` row
/// carries no password and no hash. The CLI may reset its own actor (no self-service guard on this
/// path); `pengguna buat` leaves the flag false (the admin typed that password and knows it).
#[tokio::test]
#[ignore]
async fn reset_password_menandai_wajib_ganti_mencabut_sesi_dan_tidak_membocorkan_kata_sandi() {
    let u = Uji::baru().await;
    let (admin_id, admin) = u.pengguna("pa-rp", &[Peran::PlatformAdmin], true).await;
    let nama = format!("rp-{}", Uuid::now_v7().simple());
    u.jalankan(buat(&nama, &admin)).await.unwrap();
    let target = u.id(&nama).await;
    let wajib = |id: Uuid| {
        let su = u.su.clone();
        async move {
            sqlx::query_scalar::<_, bool>(
                "SELECT ganti_password_wajib FROM admin_user WHERE pengguna_id = $1",
            )
            .bind(id)
            .fetch_one(&su)
            .await
            .unwrap()
        }
    };
    assert!(
        !wajib(target).await,
        "pengguna buat: kata sandi bukan sementara"
    );
    u.sesi(target).await;
    u.sesi(target).await;
    let hash_lama: String =
        sqlx::query_scalar("SELECT password_hash FROM admin_user WHERE pengguna_id = $1")
            .bind(target)
            .fetch_one(&u.su)
            .await
            .unwrap();

    let reset = |username: &str, oleh: &str| Perintah::PenggunaResetPassword {
        username: username.to_owned(),
        oleh: oleh.to_owned(),
        alasan: alasan(),
    };
    u.jalankan(reset(&nama, &admin)).await.unwrap();
    assert!(wajib(target).await);
    assert_eq!(u.jumlah_sesi(target).await, 0);
    let hash_baru: String =
        sqlx::query_scalar("SELECT password_hash FROM admin_user WHERE pengguna_id = $1")
            .bind(target)
            .fetch_one(&u.su)
            .await
            .unwrap();
    assert_ne!(hash_lama, hash_baru);
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT aksi, coalesce(nilai_baru::text, '') FROM audit_konfigurasi \
         WHERE entitas_jenis = 'admin_user' AND entitas_id = $1 ORDER BY terjadi_at, audit_konfigurasi_id",
    )
    .bind(target)
    .fetch_all(&u.su)
    .await
    .unwrap();
    assert_eq!(rows.len(), 2, "buat, lalu reset");
    assert_eq!(rows[1].0, "ubah");
    assert!(rows[1].1.contains("direset") && !rows[1].1.contains(NILAI_UJI));
    assert!(!rows[1].1.contains("argon2"));

    // Only an active platform admin may reset; the target must exist.
    let (_, biasa) = u.pengguna("biasa-rp", &[Peran::Operator], true).await;
    let e = u.jalankan(reset(&nama, &biasa)).await.unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::PelakuBukanAdmin(_))),
        "{e}"
    );
    let e = u.jalankan(reset("tidak-ada-rp", &admin)).await.unwrap_err();
    assert!(
        matches!(e, GalatCli::Kelola(GalatKelola::TargetTidakAda(_))),
        "{e}"
    );
    // The emergency path may reset its own actor (the HTTP path refuses that).
    u.jalankan(reset(&admin, &admin)).await.unwrap();
    assert!(wajib(admin_id).await);
}
