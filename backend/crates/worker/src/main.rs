//! Entry point proses worker (ARC-68).
//!
//! Urutan, dan alasannya:
//!
//! 1. Konfigurasi dan probe readiness, sama seperti komponen lain.
//! 2. Pool PostgreSQL peran `pr_worker` (ADR-0001 §7.2), store kuota Redis
//!    lewat `ConnectionManager` (tersambung ulang sendiri setelah Redis
//!    restart), brankas secret dari KEK, dan klien HTTP provider.
//! 3. Satu consumer per upstream pool (`nama_antrean_upstream`, ADR-0001 §6)
//!    yang menjalankan handler ARC-71 lewat [`konsumen::jalankan`]. Daftar
//!    pool dibaca ulang berkala sehingga pool baru ikut dikonsumsi tanpa
//!    restart.
//! 4. SIGINT/SIGTERM: consumer berhenti mengambil pesan, handler yang sedang
//!    berjalan diselesaikan dan di-ack, lalu proses keluar.
//!
//! `/healthz` worker membaca [`StatusKonsumen`] (ADR-0004 bagian 4.3 W3):
//! gagal bila ada loop consumer yang tidak tersambung lebih lama dari
//! [`TOLERANSI_LIVENESS`], sehingga orkestrator me-restart proses yang
//! consumer-nya berputar gagal terus (mis. 406 atau izin ditolak).
//!
//! Docker Compose tidak me-restart container yang `unhealthy`, jadi worker
//! juga mengawasi status yang sama dan keluar dengan kode non-nol saat
//! liveness gagal (ARC-226); kebijakan `restart` Compose lalu menyalakannya
//! lagi. Subcommand `worker liveness` memprobe `/healthz` untuk healthcheck
//! Compose, `worker healthcheck` memprobe `/readyz`.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use poolrouter_core::arsip::{
    PembacaArsip, PembungkusDek, PembungkusKekAwal, PenyimpanArsip, S3, pastikan_sidik_kek,
};
use poolrouter_core::config::{ArsipConfig, Component, Config, KredensialBucket};
use poolrouter_core::kuota::metrik::Komponen;
use poolrouter_core::kuota::store::KuotaRedis;
use poolrouter_core::nik_hmac::{KunciNikHmac, pastikan_sidik};
use poolrouter_core::queue::{
    ANTREAN_ARSIP, JobConsumer, QueueError, StatusKonsumen, nama_antrean_upstream,
};
use poolrouter_core::retry::AcakAwsLc;
use poolrouter_core::runtime::{self, DependencyReadiness};
use poolrouter_core::secret::Brankas;
use poolrouter_queue_apalis::{ApalisQueue, PREFETCH_BAWAAN, TOLERANSI_LIVENESS};
use poolrouter_worker::arsip::{HasilUnit, JobArsip, PREFETCH_ARSIP};
use poolrouter_worker::handler::Handler;
use poolrouter_worker::konsumen;
use poolrouter_worker::liveness::tunggu_mati;
use poolrouter_worker::restore::JobRestore;
use poolrouter_worker::upstream::PemanggilReqwest;
use redis::IntoConnectionInfo;
use secrecy::ExposeSecret;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgSslMode};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Batas tunggu satu akuisisi koneksi PostgreSQL.
const TIMEOUT_AKUISISI: Duration = Duration::from_secs(5);

/// Interval baca ulang daftar upstream pool.
const INTERVAL_DAFTAR_POOL: Duration = Duration::from_secs(60);

/// Seberapa sering worker restore memeriksa tabel permintaan.
const INTERVAL_RESTORE: Duration = Duration::from_secs(5);

/// Seberapa sering pengawas memeriksa liveness. Toleransi 90 detik sudah
/// ada di [`StatusKonsumen`]; ini hanya menambah keterlambatan deteksi.
const INTERVAL_PENGAWAS: Duration = Duration::from_secs(5);

/// Waktu drain handler setelah liveness gagal. Sambungan broker yang macet
/// tidak ikut berhenti oleh token shutdown, jadi proses dipaksa keluar bila
/// drain melewati batas ini.
const BATAS_DRAIN: Duration = Duration::from_secs(30);

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("healthcheck") {
        return runtime::healthcheck().await;
    }
    if args.first().map(String::as_str) == Some("liveness") {
        return runtime::liveness().await;
    }
    if args.iter().any(|a| a == "--check") {
        return runtime::start("worker", Component::Worker, &args).await;
    }

    runtime::init_tracing();
    let cfg = match Config::from_env(Component::Worker) {
        Ok(cfg) => cfg,
        Err(err) => {
            tracing::error!(component = "worker", error = %err, "configuration rejected");
            return std::process::ExitCode::from(2);
        }
    };
    let readiness = match DependencyReadiness::from_config(&cfg) {
        Ok(readiness) => readiness,
        Err(err) => {
            tracing::error!(component = "worker", error = %err, "readiness setup failed");
            return std::process::ExitCode::from(2);
        }
    };
    let status = StatusKonsumen::baru(TOLERANSI_LIVENESS);
    runtime::spawn_ready_server_with_liveness(Arc::new(readiness), status.clone());

    match jalankan(&cfg, status).await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!(component = "worker", error = %err, "worker stopped");
            std::process::ExitCode::FAILURE
        }
    }
}

async fn jalankan(cfg: &Config, status: Arc<StatusKonsumen>) -> Result<(), String> {
    let berhenti = CancellationToken::new();
    let mati = Arc::new(AtomicBool::new(false));
    tokio::spawn(awasi(
        Arc::clone(&status),
        berhenti.clone(),
        Arc::clone(&mati),
    ));
    let token_sinyal = berhenti.clone();
    tokio::spawn(async move {
        runtime::cancel_on_signal(token_sinyal).await;
    });

    let pool = pg_pool(cfg)?;
    poolrouter_core::skema::pastikan_skema(
        &pool,
        poolrouter_core::skema::PERCOBAAN_BAWAAN,
        poolrouter_core::skema::JEDA_BAWAAN,
    )
    .await?;
    let redis = redis_client(cfg)?;
    let koneksi_redis = redis::aio::ConnectionManager::new(redis)
        .await
        .map_err(|e| format!("redis: {e}"))?;
    let kuota = KuotaRedis::baru(koneksi_redis)
        .await
        .map_err(|e| format!("redis: {e}"))?
        .dengan_komponen(Komponen::Worker);
    let kek = cfg
        .secrets
        .get("POOLROUTER_KEK")
        .ok_or("POOLROUTER_KEK missing")?;
    let brankas = Brankas::dari_isi_kek(kek.expose_secret()).map_err(|e| e.to_string())?;
    let handler = Arc::new(Handler::baru(
        pool.clone(),
        kuota,
        PemanggilReqwest::baru()?,
        brankas,
        Box::new(AcakAwsLc::baru()),
        worker_id(),
    ));
    let antrean = Arc::new(
        ApalisQueue::connect(&rabbitmq_uri(cfg)?)
            .await
            .map_err(|e| e.to_string())?
            .dengan_penghenti(berhenti.clone())
            .dengan_prefetch(prefetch())
            .dengan_status(Arc::clone(&status)),
    );

    let mut sudah: HashSet<Uuid> = HashSet::new();
    let mut consumer = tokio::task::JoinSet::new();
    if let Some(arsip) = cfg.arsip.as_ref() {
        mulai_jalur_arsip(cfg, arsip, &berhenti, &status, &mut consumer).await?;
    } else {
        tracing::info!("worker: jalur arsip mati (POOLROUTER_ARSIP_* tidak diisi)");
    }
    loop {
        match daftar_pool(&pool).await {
            Ok(daftar) => {
                for id in daftar.into_iter().filter(|id| sudah.insert(*id)) {
                    let antrean = Arc::clone(&antrean);
                    let handler = Arc::clone(&handler);
                    consumer.spawn(async move {
                        let nama = nama_antrean_upstream(id);
                        tracing::info!(antrean = %nama, "worker: consumer mulai");
                        if let Err(galat) = konsumen::jalankan(&*antrean, &nama, handler).await {
                            tracing::error!(antrean = %nama, error = %galat, "worker: consumer berhenti");
                        }
                    });
                }
            }
            Err(galat) => {
                tracing::warn!(error = %galat, "worker: daftar upstream pool gagal dibaca")
            }
        }
        tokio::select! {
            _ = berhenti.cancelled() => break,
            _ = tokio::time::sleep(INTERVAL_DAFTAR_POOL) => {}
        }
    }
    while consumer.join_next().await.is_some() {}
    if mati.load(Ordering::SeqCst) {
        return Err("liveness gagal lebih lama dari toleransi".to_owned());
    }
    tracing::info!("worker berhenti");
    Ok(())
}

/// Jalur arsip (BE-4): consumer `pr.jobs.arsip` dengan peran `pr_job_arsip`, dan loop restore dengan peran
/// `pr_restore`. Dua pool terpisah dari pool `pr_worker` (ADR-0006 bagian 8 butir 1). Keduanya berhenti lewat
/// token `berhenti` dan ikut di-join saat shutdown.
///
/// Consumer arsip memakai koneksi broker sendiri dengan prefetch [`PREFETCH_ARSIP`] (1), bukan prefetch consumer upstream
/// (bawaan 4): satu unit arsip hidup di memori sekaligus (sampai beberapa kali ukuran provider-hari terbesar), jadi satu
/// pesan, satu provider, satu unit pada satu waktu per proses worker.
///
/// Kunci HMAC NIK dicocokkan dengan sidik yang tercatat di basis data sebelum apa pun jalan (S5): kunci lain berarti
/// pseudonim yang tidak cocok dengan arsip dan audit yang ada, jadi worker menolak start.
async fn mulai_jalur_arsip(
    cfg: &Config,
    arsip: &ArsipConfig,
    berhenti: &CancellationToken,
    status: &Arc<StatusKonsumen>,
    tugas: &mut tokio::task::JoinSet<()>,
) -> Result<(), String> {
    // Two clients, two bucket credentials (ADR-0006 amendment): the archive lane's may put, get and head, the restore
    // lane's may only get and head. The restore code is handed the read trait alone, so it cannot reach `put`.
    let klien_s3 = |k: &KredensialBucket, jalur: &str| {
        S3::dari_pengaturan(
            &arsip.bucket,
            arsip.endpoint.as_deref(),
            &arsip.region,
            arsip.allow_http,
            k.access_key_id.expose_secret(),
            k.secret_access_key.expose_secret(),
            format!("bucket {} ({jalur})", arsip.bucket),
        )
        .map_err(|e| e.to_string())
    };
    let penyimpan: Arc<dyn PenyimpanArsip> = Arc::new(klien_s3(&arsip.job, "arsip")?);
    let pembaca_restore: Arc<dyn PembacaArsip> = Arc::new(klien_s3(&arsip.restore, "restore")?);
    let pembungkus: Arc<dyn PembungkusDek> = Arc::new(
        PembungkusKekAwal::dari_isi_kek(arsip.kek.expose_secret()).map_err(|e| e.to_string())?,
    );
    let kunci_nik = Arc::new(
        KunciNikHmac::dari_secret(arsip.nik_hmac_key.expose_secret()).map_err(|e| e.to_string())?,
    );
    let pool_job = pg_pool(cfg)?;
    pastikan_sidik(&pool_job, &kunci_nik)
        .await
        .map_err(|e| format!("POOLROUTER_NIK_HMAC_KEY ditolak: {e}"))?;
    pastikan_sidik_kek(&pool_job, &*pembungkus)
        .await
        .map_err(|e| format!("POOLROUTER_ARSIP_KEK ditolak: {e}"))?;
    let job = Arc::new(JobArsip::baru(
        pool_job,
        Arc::clone(&penyimpan),
        Arc::clone(&pembungkus),
        kunci_nik,
    ));
    let antrean = Arc::new(
        ApalisQueue::connect(&rabbitmq_uri(cfg)?)
            .await
            .map_err(|e| e.to_string())?
            .dengan_penghenti(berhenti.clone())
            .dengan_prefetch(PREFETCH_ARSIP)
            .dengan_status(Arc::clone(status)),
    );
    let restore = Arc::new(JobRestore::baru(pg_pool(cfg)?, pembaca_restore, pembungkus));

    tugas.spawn(async move {
        tracing::info!(antrean = ANTREAN_ARSIP, "worker: consumer arsip mulai");
        let hasil = antrean
            .run(ANTREAN_ARSIP, move |provider_id| {
                let job = Arc::clone(&job);
                async move {
                    arsipkan_provider(&job, provider_id).await;
                    Ok::<(), QueueError>(())
                }
            })
            .await;
        if let Err(galat) = hasil {
            tracing::error!(error = %galat, "worker: consumer arsip berhenti");
        }
    });

    let berhenti = berhenti.clone();
    tugas.spawn(async move {
        tracing::info!("worker: loop restore mulai");
        loop {
            match restore.jalankan_siklus().await {
                Ok(r) if !(r.siap.is_empty() && r.gagal.is_empty() && r.kedaluwarsa == 0) => {
                    tracing::info!(
                        siap = r.siap.len(),
                        gagal = r.gagal.len(),
                        kedaluwarsa = r.kedaluwarsa,
                        "restore: siklus selesai"
                    );
                }
                Ok(_) => {}
                Err(galat) => tracing::warn!(error = %galat, "restore: siklus gagal"),
            }
            tokio::select! {
                _ = berhenti.cancelled() => break,
                _ = tokio::time::sleep(INTERVAL_RESTORE) => {}
            }
        }
    });
    Ok(())
}

/// Satu pesan arsip: unit yang jatuh tempo, lalu pelepasan baris yang tadinya ditahan data balikan. Hasil dicatat ke log; pesan selalu di-ack. Kegagalan satu unit tidak boleh menjadi pesan DLQ yang
/// menumpuk setiap siklus controller: controller menerbitkan ulang provider yang masih punya unit jatuh tempo, itulah
/// jadwal coba ulangnya. Log tidak memuat NIK, payload, atau kunci.
async fn arsipkan_provider(job: &JobArsip, provider_id: Uuid) {
    match job.jalankan_provider(provider_id).await {
        Ok(hasil) => {
            for (tanggal, h) in hasil {
                match h {
                    Ok(HasilUnit::Selesai { baris, dihapus }) => {
                        tracing::info!(provider_id = %provider_id, tanggal = %tanggal, baris, dihapus, "arsip: unit selesai");
                    }
                    Ok(HasilUnit::Dilewati(alasan)) => {
                        tracing::debug!(provider_id = %provider_id, tanggal = %tanggal, alasan = ?alasan, "arsip: unit dilewati");
                    }
                    Err(galat) => {
                        tracing::error!(provider_id = %provider_id, tanggal = %tanggal, error = %galat, "arsip: unit gagal");
                    }
                }
            }
        }
        Err(galat) => {
            tracing::error!(provider_id = %provider_id, error = %galat, "arsip: daftar unit gagal dibaca");
        }
    }
    // The second pass: rows data balikan held at the first pass and no longer holds (same message, same lane: switching
    // the archive lane off stops it with the rest).
    match job.lepas_ditahan_provider(provider_id).await {
        Ok(hasil) => {
            for (tanggal, h) in hasil {
                match h {
                    Ok(dilepas) if dilepas > 0 => {
                        tracing::info!(provider_id = %provider_id, tanggal = %tanggal, dilepas, "arsip: baris tahanan data balikan dilepas");
                    }
                    Ok(_) => {}
                    Err(galat) => {
                        tracing::error!(provider_id = %provider_id, tanggal = %tanggal, error = %galat, "arsip: pelepasan baris tahanan gagal");
                    }
                }
            }
        }
        Err(galat) => {
            tracing::error!(provider_id = %provider_id, error = %galat, "arsip: daftar unit pelepasan gagal dibaca");
        }
    }
}

/// Saat liveness gagal: tandai `mati`, hentikan consumer lewat `berhenti`
/// (handler berjalan selesai dan di-ack), lalu paksa keluar bila drain
/// melewati [`BATAS_DRAIN`]. Kode keluar non-nol memicu kebijakan restart.
async fn awasi(status: Arc<StatusKonsumen>, berhenti: CancellationToken, mati: Arc<AtomicBool>) {
    tokio::select! {
        // Shutdown biasa: pengawas tidak diperlukan lagi.
        _ = berhenti.cancelled() => return,
        _ = tunggu_mati(&*status, INTERVAL_PENGAWAS) => {}
    }
    tracing::error!("worker: liveness gagal, keluar agar di-restart orkestrator");
    mati.store(true, Ordering::SeqCst);
    berhenti.cancel();
    tokio::time::sleep(BATAS_DRAIN).await;
    tracing::error!("worker: drain melewati batas, keluar paksa");
    std::process::exit(1);
}

/// Semua upstream pool, aktif atau tidak: pesan untuk pool nonaktif tetap
/// dikonsumsi supaya gerbang dispatch (§3a.4) menutupnya.
async fn daftar_pool(pool: &sqlx::PgPool) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar("SELECT upstream_pool_id FROM upstream_pool")
        .fetch_all(pool)
        .await
}

/// `transaction_log.worker_id`: hostname container bila ada.
fn worker_id() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| format!("worker-{}", Uuid::now_v7()))
}

/// `POOLROUTER_WORKER_PREFETCH`, bawaan [`PREFETCH_BAWAAN`].
fn prefetch() -> u16 {
    std::env::var("POOLROUTER_WORKER_PREFETCH")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .filter(|p| *p > 0)
        .unwrap_or(PREFETCH_BAWAAN)
}

/// Pool lazy. Job arsip dan restore membuka pool sendiri (akun basis data yang sama) hanya bila jalur arsip menyala.
fn pg_pool(cfg: &Config) -> Result<sqlx::PgPool, String> {
    let opts = PgConnectOptions::new()
        .host(&cfg.postgres.host)
        .port(cfg.postgres.port)
        .database(&cfg.postgres.name)
        .username(&cfg.postgres.user)
        .password(cfg.postgres.password())
        .ssl_mode(ssl_mode(&cfg.postgres.sslmode)?);
    Ok(PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(TIMEOUT_AKUISISI)
        .connect_lazy_with(opts))
}

fn ssl_mode(raw: &str) -> Result<PgSslMode, String> {
    raw.parse()
        .map_err(|_| "POOLROUTER_DB_SSLMODE is not a PostgreSQL ssl mode".to_owned())
}

/// URI AMQP lewat [`runtime::amqp_uri`] (kredensial di-percent-encode).
/// Password hanya ada di `String` hasil, tidak pernah di-log.
fn rabbitmq_uri(cfg: &Config) -> Result<String, String> {
    let r = cfg
        .rabbitmq
        .as_ref()
        .ok_or_else(|| "rabbitmq configuration missing".to_owned())?;
    Ok(runtime::amqp_uri(r))
}

fn redis_client(cfg: &Config) -> Result<redis::Client, String> {
    let r = cfg
        .redis
        .as_ref()
        .ok_or_else(|| "redis configuration missing".to_owned())?;
    let info = redis::ConnectionAddr::Tcp(r.host.clone(), r.port)
        .into_connection_info()
        .map_err(|_| "redis configuration is not valid".to_owned())?
        .set_redis_settings(
            redis::RedisConnectionInfo::default().set_password(r.password.expose_secret()),
        );
    redis::Client::open(info).map_err(|_| "redis configuration is not valid".to_owned())
}
