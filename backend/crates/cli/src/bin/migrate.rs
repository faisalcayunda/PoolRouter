//! Titik masuk `migrate`: menerapkan `backend/migrations/` sebagai akun basis data yang sama dengan aplikasi
//! (ADR-0001 §7.2, amandemen 2026-11-19: satu akun). Dijalankan sekali oleh service Compose `migrate`
//! (ikut setiap `up`, sebelum service aplikasi), bukan oleh aplikasi.

use std::process::ExitCode;
use std::time::Duration;

use poolrouter_cli::migrasi::{
    HasilBootstrap, MIGRATOR, PERINGATAN_SISA_BOOTSTRAP, bootstrap_admin, jumlah_tercatat, terapkan,
};
use poolrouter_core::config::{Component, Config};
use secrecy::ExposeSecret;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgSslMode};

#[tokio::main]
async fn main() -> ExitCode {
    let cfg = match Config::from_env(Component::Migrate) {
        Ok(cfg) => cfg,
        Err(e) => {
            eprintln!("migrate: {e}");
            return ExitCode::from(2);
        }
    };
    let Ok(ssl) = cfg.postgres.sslmode.parse::<PgSslMode>() else {
        eprintln!("migrate: POOLROUTER_DB_SSLMODE bukan mode ssl PostgreSQL");
        return ExitCode::from(2);
    };
    let opsi = PgConnectOptions::new()
        .host(&cfg.postgres.host)
        .port(cfg.postgres.port)
        .database(&cfg.postgres.name)
        .username(&cfg.postgres.user)
        .password(cfg.postgres.password())
        .ssl_mode(ssl);
    let pool = match PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(opsi)
        .await
    {
        Ok(pool) => pool,
        Err(e) => {
            eprintln!("migrate: tidak bisa tersambung ke basis data: {e}");
            return ExitCode::FAILURE;
        }
    };
    let sebelum = jumlah_tercatat(&pool).await.unwrap_or(0);
    match terapkan(&pool).await {
        Ok(()) => {
            let sesudah = jumlah_tercatat(&pool).await.unwrap_or(sebelum);
            println!(
                "migrate: skema mutakhir; {} migrasi baru diterapkan ({} dikenal)",
                sesudah - sebelum,
                MIGRATOR.iter().count()
            );
        }
        Err(e) => {
            eprintln!("migrate: gagal: {e}");
            return ExitCode::FAILURE;
        }
    }

    // Platform admin pertama dari POOLROUTER_BOOTSTRAP_ADMIN_* (ADR-0013). Sesudah skema, supaya tabelnya
    // pasti ada. Variabelnya tetap terlihat lewat `inspect` selama masih diisi, jadi admin yang sudah ada
    // dilaporkan sebagai WARN (exit 0), dan galat basis data menggagalkan job (exit 1).
    if let Some(admin) = &cfg.bootstrap_admin {
        match bootstrap_admin(&pool, &admin.username, admin.password.expose_secret()).await {
            Ok(HasilBootstrap::Dibuat(_)) => println!(
                "migrate: platform_admin pertama `{}` dibuat; hapus POOLROUTER_BOOTSTRAP_ADMIN_* dari lingkungan",
                admin.username
            ),
            Ok(HasilBootstrap::SudahAda) => eprintln!("{PERINGATAN_SISA_BOOTSTRAP}"),
            Err(e) => {
                eprintln!("migrate: bootstrap platform_admin gagal: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}
