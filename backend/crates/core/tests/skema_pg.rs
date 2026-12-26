//! Startup schema guard against a real PostgreSQL (`poolrouter_core::skema`).
//! Run by `make -C backend uji-pg`; `#[ignore]`d because it needs `POOLROUTER_TEST_DATABASE_URL_SU` (setup) and
//! `POOLROUTER_TEST_DATABASE_URL_API` (the role the webserver uses). Each test builds its own schema holding a
//! `_sqlx_migrations` table and points the `pr_api` connection at it with `search_path`, so nothing touches the
//! real table and the tests do not depend on how the harness applied the migrations.

use std::time::Duration;

use poolrouter_core::skema::{pastikan_skema, versi_tertanam};
use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use uuid::Uuid;

fn url(var: &str) -> String {
    std::env::var(var)
        .unwrap_or_else(|_| panic!("{var} belum diset; jalankan lewat `make -C backend uji-pg`"))
}

/// Setup statements built from a schema name this test generated itself (never user input).
async fn ddl(pool: &PgPool, sql: String) {
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .execute(pool)
        .await
        .expect("ddl");
}

struct Skema {
    su: PgPool,
    nama: String,
    api: PgPool,
}

impl Skema {
    /// A schema with a `_sqlx_migrations` table holding `versi` (all successful), readable by the one database account.
    async fn baru(versi: &[i64]) -> Self {
        let su = PgPool::connect(&url("POOLROUTER_TEST_DATABASE_URL"))
            .await
            .expect("database account");
        let nama = format!("skema_uji_{}", Uuid::now_v7().simple());
        ddl(&su, format!("CREATE SCHEMA {nama}")).await;
        ddl(&su, format!("CREATE TABLE {nama}._sqlx_migrations (version bigint PRIMARY KEY, success boolean NOT NULL)")).await;
        for v in versi {
            ddl(
                &su,
                format!("INSERT INTO {nama}._sqlx_migrations VALUES ({v}, true)"),
            )
            .await;
        }
        let opts: PgConnectOptions = url("POOLROUTER_TEST_DATABASE_URL_API")
            .parse()
            .expect("url");
        let api = PgPoolOptions::new()
            .max_connections(1)
            .connect_lazy_with(opts.options([("search_path", nama.as_str())]));
        Self { su, nama, api }
    }

    async fn buang(self) {
        self.api.close().await;
        ddl(&self.su, format!("DROP SCHEMA {} CASCADE", self.nama)).await;
    }
}

async fn jalankan(s: &Skema) -> Result<(), String> {
    pastikan_skema(&s.api, 1, Duration::from_millis(10)).await
}

#[tokio::test]
#[ignore = "needs POOLROUTER_TEST_DATABASE_URL_SU and POOLROUTER_TEST_DATABASE_URL_API"]
async fn database_behind_the_embedded_version_is_refused_naming_both_versions() {
    let tertanam = versi_tertanam();
    let s = Skema::baru(&[tertanam - 1]).await;
    let err = jalankan(&s).await.expect_err("behind must be refused");
    assert!(
        err.contains(&tertanam.to_string()) && err.contains(&(tertanam - 1).to_string()),
        "{err}"
    );
    s.buang().await;
}

#[tokio::test]
#[ignore = "needs POOLROUTER_TEST_DATABASE_URL_SU and POOLROUTER_TEST_DATABASE_URL_API"]
async fn database_at_the_embedded_version_starts() {
    let s = Skema::baru(&[versi_tertanam() - 1, versi_tertanam()]).await;
    jalankan(&s).await.expect("equal must start");
    s.buang().await;
}

#[tokio::test]
#[ignore = "needs POOLROUTER_TEST_DATABASE_URL_SU and POOLROUTER_TEST_DATABASE_URL_API"]
async fn database_ahead_of_the_embedded_version_starts_with_a_warning() {
    let s = Skema::baru(&[versi_tertanam(), versi_tertanam() + 1]).await;
    jalankan(&s).await.expect("ahead is allowed");
    s.buang().await;
}

#[tokio::test]
#[ignore = "needs POOLROUTER_TEST_DATABASE_URL_SU and POOLROUTER_TEST_DATABASE_URL_API"]
async fn failed_migration_row_does_not_count_and_missing_table_is_behind() {
    let s = Skema::baru(&[]).await;
    ddl(
        &s.su,
        format!(
            "INSERT INTO {}._sqlx_migrations VALUES ({}, false)",
            s.nama,
            versi_tertanam()
        ),
    )
    .await;
    let err = jalankan(&s).await.expect_err("only a failed row: behind");
    assert!(err.contains("none recorded"), "{err}");
    ddl(&s.su, format!("DROP TABLE {}._sqlx_migrations", s.nama)).await;
    let err = jalankan(&s).await.expect_err("no table: behind");
    assert!(err.contains("no _sqlx_migrations table"), "{err}");
    s.buang().await;
}

/// ADR-0014 D1 / plan task 1: the F2 migration is embedded, and rows written the way F0 and F1 code writes them read back the
/// defaults, so a downstream pool with one route behaves as before (R-1). Works inside a transaction that is rolled back.
#[tokio::test]
#[ignore = "needs POOLROUTER_TEST_DATABASE_URL"]
async fn f2_columns_exist_and_old_style_rows_read_the_defaults() {
    assert!(
        versi_tertanam() >= 20261126000001,
        "the F2 migration is not embedded"
    );
    let db = PgPool::connect(&url("POOLROUTER_TEST_DATABASE_URL"))
        .await
        .expect("database account");
    let mut tx = db.begin().await.expect("begin");
    let (provider, upstream, downstream) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("INSERT INTO provider (provider_id, nama) VALUES ($1, $2)")
        .bind(provider)
        .bind(format!("f2-{provider}"))
        .execute(&mut *tx)
        .await
        .expect("provider");
    sqlx::query("INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian) VALUES ($1, $2, $3, 100)")
        .bind(upstream)
        .bind(provider)
        .bind(format!("f2-{upstream}"))
        .execute(&mut *tx)
        .await
        .expect("upstream pool");
    sqlx::query(
        "INSERT INTO downstream_pool (downstream_pool_id, nama, prioritas) VALUES ($1, $2, 1)",
    )
    .bind(downstream)
    .bind(format!("f2-{downstream}"))
    .execute(&mut *tx)
    .await
    .expect("downstream pool");
    sqlx::query(
        "INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) VALUES ($1, $2)",
    )
    .bind(downstream)
    .bind(upstream)
    .execute(&mut *tx)
    .await
    .expect("route");
    let rute: (i16, i16, bool) = sqlx::query_as(
        "SELECT prioritas_rute, bobot, aktif FROM downstream_pool_rute WHERE downstream_pool_id = $1",
    )
    .bind(downstream)
    .fetch_one(&mut *tx)
    .await
    .expect("route columns");
    assert_eq!(rute, (1, 1, true));
    let strategi: String = sqlx::query_scalar(
        "SELECT strategi_rute FROM downstream_pool WHERE downstream_pool_id = $1",
    )
    .bind(downstream)
    .fetch_one(&mut *tx)
    .await
    .expect("strategy column");
    assert_eq!(strategi, "urutan");
    let tabel: Option<String> =
        sqlx::query_scalar("SELECT to_regclass('upstream_pool_secret')::text")
            .fetch_one(&mut *tx)
            .await
            .expect("regclass");
    assert_eq!(tabel.as_deref(), Some("upstream_pool_secret"));
    tx.rollback().await.expect("rollback");
}

/// ADR-0014 D3 butir 4: the seven account health settings the migration seeds are the defaults in Rust, and the cache serves a
/// value for 30 s before it reads PostgreSQL again.
#[tokio::test]
#[ignore = "needs POOLROUTER_TEST_DATABASE_URL"]
async fn account_health_settings_match_the_rust_defaults_and_are_cached_for_30_seconds() {
    use poolrouter_core::rute::sehat::{CacheKonfigurasiSehat, KonfigurasiSehat};
    use std::time::Instant;

    let db = PgPool::connect(&url("POOLROUTER_TEST_DATABASE_URL"))
        .await
        .expect("database account");
    let cache = CacheKonfigurasiSehat::baru();
    let t0 = Instant::now();
    let awal = cache.baca_pada(&db, t0).await;

    let ubah = |nilai: i32| {
        let db = db.clone();
        async move {
            sqlx::query("UPDATE konfigurasi_platform SET nilai = to_jsonb($1::int) WHERE kunci = 'akun_ambang_gagal_beruntun'")
                .bind(nilai)
                .execute(&db)
                .await
                .expect("update setting");
        }
    };
    ubah(9).await;
    let dalam_jendela = cache.baca_pada(&db, t0 + Duration::from_secs(29)).await;
    let sesudah = cache.baca_pada(&db, t0 + Duration::from_secs(30)).await;
    ubah(5).await; // back to the seeded value before any assertion can fail

    assert_eq!(
        awal,
        KonfigurasiSehat::bawaan(),
        "migration seeds and Rust defaults drifted"
    );
    assert_eq!(
        dalam_jendela.ambang_gagal_beruntun, 5,
        "within 30 s the cached value answers"
    );
    assert_eq!(
        sesudah.ambang_gagal_beruntun, 9,
        "after 30 s PostgreSQL is read again"
    );
}
