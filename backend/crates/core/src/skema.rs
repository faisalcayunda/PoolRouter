//! Schema version embedded in the binary, and the startup guard that compares it with the database.
//!
//! `backend/migrations/` is embedded at build time, so an image carries exactly the schema of its own
//! revision. The `migrate` job applies it ([`MIGRATOR`]); the webserver, controller and worker call
//! [`pastikan_skema`] before they serve anything, so a deploy that skipped (or failed) `migrate` stops
//! here instead of running new code on an old schema, whatever tool started the containers.
//!
//! Policy (deploy runbook, "Rollback"): migrations must stay backward compatible, so a database that is
//! AHEAD of the binary (an image rollback after a migration) is allowed with a warning. A database that
//! is BEHIND, or that has no `_sqlx_migrations` at all, is refused. A database that cannot be reached is
//! reported as such, never as "behind".

use std::time::Duration;

use sqlx::PgPool;
use sqlx::migrate::Migrator;

/// Every migration in `backend/migrations/`, ordered by version.
///
/// `ignore_missing`: a database already migrated by a NEWER image still holds versions this image does
/// not know. Without the flag `run` fails with `VersionMissing`, so the `migrate` job (and with it every
/// service behind it) would refuse to start after an image rollback. Checksums of the versions this image
/// does know are still verified.
pub static MIGRATOR: Migrator = Migrator {
    ignore_missing: true,
    ..sqlx::migrate!("../../migrations")
};

/// Newest migration version embedded in this binary (0 when there are none).
pub fn versi_tertanam() -> i64 {
    MIGRATOR.iter().map(|m| m.version).max().unwrap_or(0)
}

/// Outcome of comparing the embedded version with the one the database reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Putusan {
    /// Same newest version: start.
    Cocok,
    /// The database has migrations this binary does not know: allowed (backward compatible rule).
    DbLebihBaru,
    /// The database lacks the newest embedded migration (or records none): refuse.
    DbTertinggal,
}

/// Compare the embedded version with the newest successful one in the database (`None` = nothing recorded).
pub fn bandingkan(diharapkan: i64, ditemukan: Option<i64>) -> Putusan {
    match ditemukan {
        None => Putusan::DbTertinggal,
        Some(v) if v == diharapkan => Putusan::Cocok,
        Some(v) if v > diharapkan => Putusan::DbLebihBaru,
        Some(_) => Putusan::DbTertinggal,
    }
}

/// Attempts and pause used by the binaries while the database is unreachable (about 30 s in total).
pub const PERCOBAAN_BAWAAN: u32 = 10;
pub const JEDA_BAWAAN: Duration = Duration::from_secs(3);

/// What the database said about its newest migration.
enum Bacaan {
    Versi(Option<i64>),
    /// `_sqlx_migrations` does not exist.
    TanpaTabel,
    /// The role cannot read `_sqlx_migrations`: the grant migration is itself not applied yet.
    TanpaIzin,
}

async fn baca_versi(pool: &PgPool) -> Result<Bacaan, sqlx::Error> {
    match sqlx::query_scalar::<_, Option<i64>>(
        "SELECT max(version) FROM _sqlx_migrations WHERE success",
    )
    .fetch_one(pool)
    .await
    {
        Ok(v) => Ok(Bacaan::Versi(v)),
        Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some("42P01") => {
            Ok(Bacaan::TanpaTabel)
        }
        Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some("42501") => {
            Ok(Bacaan::TanpaIzin)
        }
        Err(e) => Err(e),
    }
}

/// Refuse to continue unless the database has applied the newest embedded migration.
///
/// Returns `Err(message)` (one line, meant for a single error log entry) when the schema is behind or
/// cannot be verified. A database that is ahead logs a warning and returns `Ok`. Connection problems are
/// retried `percobaan` times, `jeda` apart, because the pools are lazy and a database that is still
/// starting must not read as a schema problem.
pub async fn pastikan_skema(pool: &PgPool, percobaan: u32, jeda: Duration) -> Result<(), String> {
    let diharapkan = versi_tertanam();
    let mut terakhir = String::new();
    for ke in 1..=percobaan.max(1) {
        match baca_versi(pool).await {
            Ok(bacaan) => return putuskan(diharapkan, bacaan),
            Err(e) => {
                terakhir = e.to_string();
                if ke < percobaan {
                    tracing::warn!(percobaan = ke, error = %terakhir, "cannot read the schema version yet, retrying");
                    tokio::time::sleep(jeda).await;
                }
            }
        }
    }
    Err(format!(
        "cannot verify the database schema (expected migration {diharapkan}): database unreachable after {percobaan} attempts: {terakhir}"
    ))
}

fn putuskan(diharapkan: i64, bacaan: Bacaan) -> Result<(), String> {
    let (ditemukan, uraian) = match bacaan {
        Bacaan::Versi(v) => (v, v.map_or("none recorded".to_owned(), |v| v.to_string())),
        Bacaan::TanpaTabel => (None, "no _sqlx_migrations table".to_owned()),
        Bacaan::TanpaIzin => (
            None,
            "_sqlx_migrations not readable by this role (the newest grant migration is not applied)".to_owned(),
        ),
    };
    match bandingkan(diharapkan, ditemukan) {
        Putusan::Cocok => Ok(()),
        Putusan::DbLebihBaru => {
            tracing::warn!(
                expected = diharapkan,
                found = %uraian,
                "database schema is ahead of this binary (image rollback after a migration); continuing, migrations must stay backward compatible"
            );
            Ok(())
        }
        Putusan::DbTertinggal => Err(format!(
            "database schema is behind this binary: expected migration {diharapkan}, found {uraian}; run the migrate job (make compose-migrate) and start again"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_version_starts() {
        assert_eq!(bandingkan(20, Some(20)), Putusan::Cocok);
    }

    #[test]
    fn older_or_missing_version_is_refused() {
        assert_eq!(bandingkan(20, Some(19)), Putusan::DbTertinggal);
        assert_eq!(bandingkan(20, None), Putusan::DbTertinggal);
    }

    #[test]
    fn newer_version_is_allowed() {
        assert_eq!(bandingkan(20, Some(21)), Putusan::DbLebihBaru);
    }

    #[test]
    fn refusal_names_expected_and_found_versions() {
        let msg = putuskan(20261122000001, Bacaan::Versi(Some(20261121000004))).unwrap_err();
        assert!(
            msg.contains("20261122000001") && msg.contains("20261121000004"),
            "{msg}"
        );
        let msg = putuskan(5, Bacaan::TanpaTabel).unwrap_err();
        assert!(
            msg.contains("expected migration 5") && msg.contains("no _sqlx_migrations table"),
            "{msg}"
        );
        assert!(putuskan(5, Bacaan::Versi(Some(6))).is_ok());
    }

    #[test]
    fn embedded_version_is_the_newest_file() {
        assert!(versi_tertanam() >= 20261121000004);
        assert!(MIGRATOR.ignore_missing);
    }
}
