//! Penerap migrasi skema (ADR-0001 §7.2, amandemen 2026-11-19: satu akun database untuk migrasi dan aplikasi).
//!
//! `backend/migrations/` disematkan ke biner saat build, jadi image memuat skema yang sama dengan
//! revisi kodenya dan tidak butuh mount atau sqlx-cli. Biner `migrate` (service Compose `migrate`)
//! memakai `Component::Migrate`, yaitu hanya role owner, terpisah dari `backend-cli` yang berjalan
//! sebagai `pr_admin_api` (ADR-0003 §3.6c).
//!
//! Konvensi berkas sama dengan penerap uji (`backend/db/test/run.sh`): satu berkas per versi, tanpa
//! pasangan `.down` (rollback ada di `backend/db/rollback/`), dan baris pertama `-- no-transaction`
//! untuk `CREATE INDEX CONCURRENTLY` (ARC-199). sqlx mengenali penanda itu.

use poolrouter_core::admin::kelola_pengguna::{self as kelola, GalatKelola};
use poolrouter_core::audit::Alasan;
use sqlx::PgPool;
use sqlx::migrate::MigrateError;
use uuid::Uuid;

/// Semua migrasi di `backend/migrations/`, urut menurut versi. Disematkan di core (`skema`) supaya
/// webserver, controller dan worker tahu versi terbaru yang harus ada di basis data saat start.
pub use poolrouter_core::skema::MIGRATOR;

/// Terapkan migrasi yang belum tercatat di `_sqlx_migrations`. Aman diulang: yang sudah tercatat
/// dilewati, dan checksum berkas yang sudah diterapkan dicek (berkas lama tidak boleh diubah).
///
/// Basis data yang pernah dimigrasi manual lewat psql tidak punya `_sqlx_migrations`, sehingga semua
/// migrasi akan dicoba lagi dan gagal pada objek yang sudah ada. Tandai dulu secara manual.
pub async fn terapkan(pool: &PgPool) -> Result<(), MigrateError> {
    MIGRATOR.run(pool).await
}

/// Alasan di audit untuk platform_admin pertama yang dibuat job migrate (ADR-0013).
pub const ALASAN_BOOTSTRAP: &str = "bootstrap platform_admin pertama dari POOLROUTER_BOOTSTRAP_ADMIN_* oleh job migrate (ADR-0013)";

/// Printed to stderr when admin accounts already exist but the bootstrap pair is still in the environment.
/// The pair is never used again, yet a leftover password stays readable through `inspect` and the env
/// file, so the message says to remove it. Names the variables only.
pub const PERINGATAN_SISA_BOOTSTRAP: &str = "migrate: WARN: POOLROUTER_BOOTSTRAP_ADMIN_USERNAME and POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD are still set, but admin accounts already exist, so the bootstrap variables are not used. REMOVE them from the env file now: a leftover first-admin password stays readable.";

/// Hasil [`bootstrap_admin`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HasilBootstrap {
    /// `admin_user` kosong, platform_admin pertama dibuat.
    Dibuat(Uuid),
    /// Sudah ada akun admin (aktif atau tidak): tidak ada yang berubah.
    SudahAda,
}

/// Buat platform_admin pertama dari `POOLROUTER_BOOTSTRAP_ADMIN_*` bila `admin_user` kosong. Dipanggil
/// job migrate sesudah [`terapkan`], jadi skema pasti ada. `EXISTS` dicek lebih dulu supaya hash argon2
/// yang mahal tidak jalan di setiap migrate; `kelola::bootstrap` memeriksanya lagi di bawah advisory
/// lock, jadi dua job bersamaan tetap menghasilkan satu admin (yang kalah dilaporkan [`SudahAda`]).
/// Tidak membuat ulang admin yang dihapus lewat aplikasi: aplikasi tidak punya jalur hapus akun
/// (`pr_admin_api` tanpa DELETE) dan `EXISTS` menghitung akun nonaktif juga. Galat basis data atau
/// password yang ditolak kebijakan dikembalikan apa adanya.
///
/// [`SudahAda`]: HasilBootstrap::SudahAda
pub async fn bootstrap_admin(
    pool: &PgPool,
    username: &str,
    password: &str,
) -> Result<HasilBootstrap, GalatKelola> {
    let ada: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM admin_user)")
        .fetch_one(pool)
        .await?;
    if ada {
        return Ok(HasilBootstrap::SudahAda);
    }
    let alasan = Alasan::baru(ALASAN_BOOTSTRAP)?;
    match kelola::bootstrap(pool, username, password, &alasan).await {
        Ok(id) => Ok(HasilBootstrap::Dibuat(id)),
        Err(GalatKelola::BootstrapDitolak) => Ok(HasilBootstrap::SudahAda),
        Err(e) => Err(e),
    }
}

/// Jumlah migrasi yang sudah tercatat di `_sqlx_migrations` (0 bila tabelnya belum ada). Dua kali
/// pembacaan, sebelum dan sesudah [`terapkan`], menghasilkan berapa migrasi yang baru diterapkan.
pub async fn jumlah_tercatat(pool: &PgPool) -> Result<i64, sqlx::Error> {
    let ada: bool = sqlx::query_scalar("SELECT to_regclass('_sqlx_migrations') IS NOT NULL")
        .fetch_one(pool)
        .await?;
    if !ada {
        return Ok(0);
    }
    sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations WHERE success")
        .fetch_one(pool)
        .await
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::MIGRATOR;

    fn berkas_sql() -> Vec<(i64, bool)> {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
        let mut hasil: Vec<(i64, bool)> = std::fs::read_dir(&dir)
            .expect("backend/migrations terbaca")
            .map(|e| e.expect("entri direktori").path())
            .filter(|p| p.extension().is_some_and(|x| x == "sql"))
            .map(|p| {
                let nama = p.file_name().and_then(|n| n.to_str()).expect("nama berkas");
                let versi = nama
                    .split('_')
                    .next()
                    .and_then(|v| v.parse::<i64>().ok())
                    .unwrap_or_else(|| panic!("{nama}: awalan bukan versi numerik"));
                let isi = std::fs::read_to_string(&p).expect("isi berkas");
                (versi, isi.starts_with("-- no-transaction"))
            })
            .collect();
        hasil.sort_unstable();
        hasil
    }

    #[test]
    fn leftover_bootstrap_warning_is_explicit_and_names_both_variables() {
        let w = super::PERINGATAN_SISA_BOOTSTRAP;
        for needle in [
            "WARN",
            "POOLROUTER_BOOTSTRAP_ADMIN_USERNAME",
            "POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD",
            "still set",
            "not used",
            "REMOVE",
        ] {
            assert!(w.contains(needle), "warning lacks {needle:?}: {w}");
        }
    }

    #[test]
    fn migrator_memuat_setiap_berkas_migrasi_dengan_mode_transaksinya() {
        let di_disk = berkas_sql();
        assert!(
            !di_disk.is_empty(),
            "tidak ada migrasi di backend/migrations"
        );
        let tersemat: Vec<(i64, bool)> = MIGRATOR.iter().map(|m| (m.version, m.no_tx)).collect();
        assert_eq!(tersemat, di_disk);
    }
}
