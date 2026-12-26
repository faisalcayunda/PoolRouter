//! `getDashboard` — dashboard lalu lintas dan isu bergaya 9router.
//!
//! Membaca agregat lalu lintas, galat, latensi, antrean, webhook, dan data
//! balikan langsung dari PostgreSQL (`v_transaction_log_tersamar`,
//! `v_request_tersamar`, `webhook_log`, `data_balikan_batch`) serta status
//! kesehatan akun langsung dari Redis (`pr:sehat:{pool}`).
//!
//! * Tidak pernah gagal 503 hanya karena Prometheus belum disetel atau Redis
//!   tidak tersedia: kegagalan Redis hanya membuat kolom kesehatan akun bernilai
//!   `null` dan `redis_tersedia = false` (partial degradation).
//! * Tidak ada NIK mentah maupun payload transaksi yang pernah dibaca atau
//!   dikembalikan.
//! * Tersedia untuk `platform_admin` dan `operator`.

use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::time::Duration;

use axum::extract::rejection::QueryRejection;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, TimeZone, Utc};
use futures::future::join_all;
use poolrouter_core::audit::Peran;
use poolrouter_core::retry::ErrorClass;
use poolrouter_core::rute::sehat::KeadaanAkun;
use serde::Deserialize;
use uuid::Uuid;

use super::gerbang::masuk;
use super::sesi::{AdminState, Galat};
use crate::api::admin::{
    Dashboard, DashboardAntrean, DashboardDataBalikan, DashboardFilterOpsi, DashboardGalat,
    DashboardMasalahClient, DashboardMasalahHttp, DashboardMasalahItem, DashboardMasalahTolak,
    DashboardOpsiItem, DashboardRincianMasalah, DashboardRingkasan, DashboardTitikWaktu,
    DashboardUpstreamPool, DashboardWebhook, FieldError,
};
use crate::api::enums::{
    JenisMasalahDashboard, KeadaanAkunUpstream, KelasErrorUpstream, RentangDashboard,
};

const PERAN: [Peran; 2] = [Peran::PlatformAdmin, Peran::Operator];

/// Deadline untuk seluruh pembacaan dashboard.
pub const BATAS_WAKTU: Duration = Duration::from_secs(10);
const BATAS_REDIS: Duration = Duration::from_millis(500);

pub(super) const COBA_LAGI_DETIK: u64 = 5;

/// Env var legacy untuk Prometheus (opsional; tidak lagi mewajibkan 503).
pub const PROMETHEUS_URL_VAR: &str = "POOLROUTER_PROMETHEUS_URL";

/// Klien Prometheus legacy (dipertahankan agar konfigurasi listener tetap kompilasi).
#[derive(Debug, Clone)]
pub struct PrometheusKlien {
    _alamat: reqwest::Url,
}

impl PrometheusKlien {
    pub fn dari_url(url: &str) -> Result<Self, String> {
        let dasar = reqwest::Url::parse(url.trim())
            .map_err(|_| format!("{PROMETHEUS_URL_VAR} is not a URL"))?;
        if !matches!(dasar.scheme(), "http" | "https") || dasar.host_str().is_none() {
            return Err(format!("{PROMETHEUS_URL_VAR} must be an http or https URL"));
        }
        if !dasar.username().is_empty() || dasar.password().is_some() {
            return Err(format!("{PROMETHEUS_URL_VAR} must not carry credentials"));
        }
        Ok(Self { _alamat: dasar })
    }
}

impl RentangDashboard {
    fn parameter_jendela(self) -> (i64, i64) {
        // (total_detik, lebar_bucket_detik)
        match self {
            Self::LimaBelasMenit => (15 * 60, 60),
            Self::SatuJam => (3600, 120),
            Self::EnamJam => (6 * 3600, 900),
            Self::DuaPuluhEmpatJam => (24 * 3600, 3600),
            Self::TujuhHari => (7 * 24 * 3600, 6 * 3600),
        }
    }
}

#[derive(Deserialize)]
pub(super) struct DashboardQuery {
    rentang: Option<RentangDashboard>,
    client_id: Option<Uuid>,
    upstream_pool_id: Option<Uuid>,
    endpoint_id: Option<Uuid>,
}

fn galat_db_dasbor(e: &sqlx::Error) -> Galat {
    tracing::error!(error = %e, "dasbor: kueri PostgreSQL gagal");
    Galat::layanan_coba_lagi(COBA_LAGI_DETIK)
}

pub(super) async fn get_dashboard(
    State(s): State<AdminState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    query: Result<Query<DashboardQuery>, QueryRejection>,
) -> Result<Response, Galat> {
    masuk(&s, &Method::GET, &headers, peer, &PERAN, "getDashboard").await?;
    let Ok(Query(query)) = query else {
        return Err(super::gerbang::galat_validasi(vec![FieldError {
            field: "rentang",
            kode: "format",
            batas: None,
        }]));
    };

    let rentang = query.rentang.unwrap_or(RentangDashboard::SatuJam);
    let (jendela_detik, bucket_detik) = rentang.parameter_jendela();
    let sekarang = (s.jam)();
    let dari = sekarang - chrono::Duration::seconds(jendela_detik);

    let f_client = query.client_id;
    let f_pool = query.upstream_pool_id;
    let f_endpoint = query.endpoint_id;

    let dasbor = tokio::time::timeout(
        BATAS_WAKTU,
        muat_dashboard(
            &s,
            rentang,
            sekarang,
            dari,
            bucket_detik,
            f_client,
            f_pool,
            f_endpoint,
        ),
    )
    .await
    .map_err(|_| {
        tracing::warn!("dasbor: pembacaan PostgreSQL melewati batas waktu");
        Galat::layanan_coba_lagi(COBA_LAGI_DETIK)
    })??;

    Ok((StatusCode::OK, axum::Json(dasbor)).into_response())
}

#[allow(clippy::too_many_arguments)]
async fn muat_dashboard(
    s: &AdminState,
    rentang: RentangDashboard,
    sekarang: DateTime<Utc>,
    dari: DateTime<Utc>,
    bucket_detik: i64,
    f_client: Option<Uuid>,
    f_pool: Option<Uuid>,
    f_endpoint: Option<Uuid>,
) -> Result<Dashboard, Galat> {
    let (filter_opsi, mut ringkasan, deret_waktu, pool_rows) = tokio::try_join!(
        muat_opsi(&s.pool),
        muat_ringkasan(&s.pool, dari, sekarang, f_client, f_pool, f_endpoint),
        muat_deret_waktu(
            &s.pool,
            dari,
            sekarang,
            bucket_detik,
            f_client,
            f_pool,
            f_endpoint,
        ),
        muat_pools(&s.pool, dari, sekarang, f_client, f_pool, f_endpoint),
    )?;

    let (rincian_masalah, masalah_terbaru, webhook, data_balikan) = tokio::try_join!(
        muat_rincian(&s.pool, dari, sekarang, f_client, f_pool, f_endpoint),
        muat_isu_terbaru(&s.pool, dari, sekarang, f_client, f_pool, f_endpoint),
        muat_webhook(&s.pool, dari, sekarang, f_client),
        muat_data_balikan(&s.pool, dari, sekarang),
    )?;

    let (redis_tersedia, sehat_map) = baca_sehat_redis(s, &pool_rows.semua_id).await;

    let mut total_queued = pool_rows.tanpa_pool_queued;
    let mut total_dispatched = pool_rows.tanpa_pool_dispatched;
    let mut total_in_flight = pool_rows.tanpa_pool_in_flight;
    let upstream_pools: Vec<DashboardUpstreamPool> = pool_rows
        .pools
        .into_iter()
        .map(|p| {
            total_queued += p.queued;
            total_dispatched += p.dispatched;
            total_in_flight += p.in_flight;
            let status_sehat = sehat_map.get(&p.id);
            let tingkat = if p.percobaan > 0 {
                Some(((p.berhasil as f64) * 1000.0 / (p.percobaan as f64)).round() / 10.0)
            } else {
                None
            };
            DashboardUpstreamPool {
                upstream_pool_id: p.id,
                nama: p.nama,
                percobaan: Some(p.percobaan),
                berhasil: p.berhasil,
                http_2xx: p.http_2xx,
                http_4xx: p.http_4xx,
                http_5xx: p.http_5xx,
                tanpa_http: p.tanpa_http,
                tingkat_berhasil_persen: tingkat,
                latensi_p95_ms: p.latensi_p95_ms,
                galat: Some(p.galat),
                antrean: DashboardAntrean {
                    queued: Some(p.queued),
                    dispatched: Some(p.dispatched),
                    in_flight: Some(p.in_flight),
                },
                umur_tertua_detik: p.umur_tertua_detik,
                keadaan: status_sehat.map(|st| map_keadaan(st.keadaan)),
                pulih_pada: status_sehat.and_then(|st| st.sampai),
                gagal_beruntun: status_sehat.map(|st| i64::from(st.gagal_beruntun)),
                galat_terakhir: status_sehat.and_then(|st| st.alasan.map(str::to_owned)),
                rute_dipilih: None,
            }
        })
        .collect();

    ringkasan.antrean_aktif = total_queued + total_dispatched + total_in_flight;

    Ok(Dashboard {
        rentang,
        dihitung_pada: sekarang,
        redis_tersedia,
        filter_opsi,
        ringkasan,
        deret_waktu,
        upstream_pools,
        rincian_masalah,
        masalah_terbaru,
        antrean: DashboardAntrean {
            queued: Some(total_queued),
            dispatched: Some(total_dispatched),
            in_flight: Some(total_in_flight),
        },
        webhook,
        dlq_pesan: None,
        data_balikan,
    })
}

fn map_keadaan(k: KeadaanAkun) -> KeadaanAkunUpstream {
    match k {
        KeadaanAkun::Tertutup => KeadaanAkunUpstream::Tertutup,
        KeadaanAkun::Istirahat => KeadaanAkunUpstream::Istirahat,
        KeadaanAkun::Terbuka => KeadaanAkunUpstream::Terbuka,
        KeadaanAkun::SetengahTerbuka => KeadaanAkunUpstream::SetengahTerbuka,
    }
}

fn parse_kelas_error(s: &str) -> Option<KelasErrorUpstream> {
    Some(match ErrorClass::dari_str(s)? {
        ErrorClass::Timeout => KelasErrorUpstream::Timeout,
        ErrorClass::Koneksi => KelasErrorUpstream::Koneksi,
        ErrorClass::Tls => KelasErrorUpstream::Tls,
        ErrorClass::ResponsTidakValid => KelasErrorUpstream::ResponsTidakValid,
        ErrorClass::AuthDitolak => KelasErrorUpstream::AuthDitolak,
        ErrorClass::KuotaProviderHabis => KelasErrorUpstream::KuotaProviderHabis,
        ErrorClass::RateLimitProvider => KelasErrorUpstream::RateLimitProvider,
        ErrorClass::ProviderSementara => KelasErrorUpstream::ProviderSementara,
        ErrorClass::Lainnya => KelasErrorUpstream::Lainnya,
    })
}

async fn baca_sehat_redis(
    s: &AdminState,
    pool_ids: &[Uuid],
) -> (
    bool,
    HashMap<Uuid, poolrouter_core::rute::sehat::StatusSehat>,
) {
    if pool_ids.is_empty() {
        return (true, HashMap::new());
    }
    let futs = pool_ids.iter().map(|id| {
        let id = *id;
        let kuota = s.kuota.clone();
        async move { (id, kuota.baca_sehat(&id.to_string()).await) }
    });
    match tokio::time::timeout(BATAS_REDIS, join_all(futs)).await {
        Ok(hasil) => {
            let mut map = HashMap::new();
            let mut semua_ok = true;
            for (id, res) in hasil {
                match res {
                    Ok(st) => {
                        map.insert(id, st);
                    }
                    Err(e) => {
                        tracing::warn!(upstream_pool_id = %id, error = ?e, "dasbor: baca sehat Redis gagal (degradasi parsial)");
                        semua_ok = false;
                    }
                }
            }
            (semua_ok, map)
        }
        Err(_) => {
            tracing::warn!("dasbor: baca sehat Redis timeout (degradasi parsial)");
            (false, HashMap::new())
        }
    }
}

#[derive(sqlx::FromRow)]
struct OpsiRow {
    id: Uuid,
    nama: String,
}

async fn muat_opsi(pool: &sqlx::PgPool) -> Result<DashboardFilterOpsi, Galat> {
    let clients: Vec<OpsiRow> =
        sqlx::query_as("SELECT client_id AS id, nama FROM client ORDER BY nama, client_id")
            .fetch_all(pool)
            .await
            .map_err(|e| galat_db_dasbor(&e))?;
    let upstream_pools: Vec<OpsiRow> = sqlx::query_as(
        "SELECT upstream_pool_id AS id, nama FROM upstream_pool ORDER BY nama, upstream_pool_id",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| galat_db_dasbor(&e))?;
    let endpoints: Vec<OpsiRow> = sqlx::query_as(
        "SELECT downstream_endpoint_id AS id, nama FROM downstream_endpoint ORDER BY nama, downstream_endpoint_id",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| galat_db_dasbor(&e))?;

    let map = |v: Vec<OpsiRow>| {
        v.into_iter()
            .map(|r| DashboardOpsiItem {
                id: r.id,
                nama: r.nama,
            })
            .collect()
    };
    Ok(DashboardFilterOpsi {
        clients: map(clients),
        upstream_pools: map(upstream_pools),
        endpoints: map(endpoints),
    })
}

#[derive(sqlx::FromRow)]
struct RingkasLogRow {
    total_percobaan: i64,
    berhasil: i64,
    gagal_upstream: i64,
    p50_ms: Option<f64>,
    p95_ms: Option<f64>,
}

#[derive(sqlx::FromRow)]
struct RingkasReqRow {
    total_permintaan: i64,
    ditolak_gerbang: i64,
}

async fn muat_ringkasan(
    pool: &sqlx::PgPool,
    dari: DateTime<Utc>,
    sampai: DateTime<Utc>,
    f_client: Option<Uuid>,
    f_pool: Option<Uuid>,
    f_endpoint: Option<Uuid>,
) -> Result<DashboardRingkasan, Galat> {
    let log_row: RingkasLogRow = sqlx::query_as(
        "SELECT count(*)::bigint AS total_percobaan,
                count(*) FILTER (WHERE status_akses = 'berhasil')::bigint AS berhasil,
                count(*) FILTER (WHERE status_akses IS NOT NULL AND status_akses <> 'berhasil')::bigint AS gagal_upstream,
                percentile_cont(0.5) WITHIN GROUP (ORDER BY duration_ms) FILTER (WHERE duration_ms IS NOT NULL)::float8 AS p50_ms,
                percentile_cont(0.95) WITHIN GROUP (ORDER BY duration_ms) FILTER (WHERE duration_ms IS NOT NULL)::float8 AS p95_ms
           FROM v_transaction_log_tersamar
          WHERE requested_at >= $1 AND requested_at < $2
            AND ($3::uuid IS NULL OR client_id = $3)
            AND ($4::uuid IS NULL OR upstream_pool_id = $4)
            AND ($5::uuid IS NULL OR downstream_endpoint_id = $5)",
    )
    .bind(dari)
    .bind(sampai)
    .bind(f_client)
    .bind(f_pool)
    .bind(f_endpoint)
    .fetch_one(pool)
    .await
    .map_err(|e| galat_db_dasbor(&e))?;

    let req_row: RingkasReqRow = sqlx::query_as(
        "SELECT count(*)::bigint AS total_permintaan,
                count(*) FILTER (WHERE status = 'rejected')::bigint AS ditolak_gerbang
           FROM v_request_tersamar
          WHERE received_at >= $1 AND received_at < $2
            AND ($3::uuid IS NULL OR client_id = $3)
            AND ($4::uuid IS NULL OR upstream_pool_id = $4)
            AND ($5::uuid IS NULL OR downstream_endpoint_id = $5)",
    )
    .bind(dari)
    .bind(sampai)
    .bind(f_client)
    .bind(f_pool)
    .bind(f_endpoint)
    .fetch_one(pool)
    .await
    .map_err(|e| galat_db_dasbor(&e))?;

    let tingkat_berhasil_persen = if log_row.total_percobaan > 0 {
        Some(((log_row.berhasil as f64) * 1000.0 / (log_row.total_percobaan as f64)).round() / 10.0)
    } else {
        None
    };

    Ok(DashboardRingkasan {
        total_permintaan: req_row.total_permintaan,
        total_percobaan: log_row.total_percobaan,
        berhasil: log_row.berhasil,
        gagal_upstream: log_row.gagal_upstream,
        ditolak_gerbang: req_row.ditolak_gerbang,
        tingkat_berhasil_persen,
        latensi_p50_ms: log_row.p50_ms.map(|v| v.round() as i64),
        latensi_p95_ms: log_row.p95_ms.map(|v| v.round() as i64),
        antrean_aktif: 0,
        dlq_pesan: None,
    })
}

#[derive(sqlx::FromRow)]
struct BucketLogRow {
    bucket_epoch: i64,
    berhasil: i64,
    gagal_provider: i64,
    gagal_jaringan: i64,
    p50_ms: Option<f64>,
    p95_ms: Option<f64>,
}

#[derive(sqlx::FromRow)]
struct BucketReqRow {
    bucket_epoch: i64,
    ditolak_gerbang: i64,
}

async fn muat_deret_waktu(
    pool: &sqlx::PgPool,
    dari: DateTime<Utc>,
    sampai: DateTime<Utc>,
    bucket_detik: i64,
    f_client: Option<Uuid>,
    f_pool: Option<Uuid>,
    f_endpoint: Option<Uuid>,
) -> Result<Vec<DashboardTitikWaktu>, Galat> {
    let log_rows: Vec<BucketLogRow> = sqlx::query_as(
        "SELECT (floor(extract(epoch FROM requested_at) / $6)::bigint * $6) AS bucket_epoch,
                count(*) FILTER (WHERE status_akses = 'berhasil')::bigint AS berhasil,
                count(*) FILTER (WHERE status_akses = 'gagal_provider')::bigint AS gagal_provider,
                count(*) FILTER (WHERE status_akses IN ('gagal_jaringan', 'tidak_diketahui'))::bigint AS gagal_jaringan,
                percentile_cont(0.5) WITHIN GROUP (ORDER BY duration_ms) FILTER (WHERE duration_ms IS NOT NULL)::float8 AS p50_ms,
                percentile_cont(0.95) WITHIN GROUP (ORDER BY duration_ms) FILTER (WHERE duration_ms IS NOT NULL)::float8 AS p95_ms
           FROM v_transaction_log_tersamar
          WHERE requested_at >= $1 AND requested_at < $2
            AND ($3::uuid IS NULL OR client_id = $3)
            AND ($4::uuid IS NULL OR upstream_pool_id = $4)
            AND ($5::uuid IS NULL OR downstream_endpoint_id = $5)
          GROUP BY 1
          ORDER BY 1",
    )
    .bind(dari)
    .bind(sampai)
    .bind(f_client)
    .bind(f_pool)
    .bind(f_endpoint)
    .bind(bucket_detik)
    .fetch_all(pool)
    .await
    .map_err(|e| galat_db_dasbor(&e))?;

    let req_rows: Vec<BucketReqRow> = sqlx::query_as(
        "SELECT (floor(extract(epoch FROM received_at) / $6)::bigint * $6) AS bucket_epoch,
                count(*)::bigint AS ditolak_gerbang
           FROM v_request_tersamar
          WHERE status = 'rejected'
            AND received_at >= $1 AND received_at < $2
            AND ($3::uuid IS NULL OR client_id = $3)
            AND ($4::uuid IS NULL OR upstream_pool_id = $4)
            AND ($5::uuid IS NULL OR downstream_endpoint_id = $5)
          GROUP BY 1
          ORDER BY 1",
    )
    .bind(dari)
    .bind(sampai)
    .bind(f_client)
    .bind(f_pool)
    .bind(f_endpoint)
    .bind(bucket_detik)
    .fetch_all(pool)
    .await
    .map_err(|e| galat_db_dasbor(&e))?;

    let mut log_map: HashMap<i64, BucketLogRow> = HashMap::new();
    for r in log_rows {
        log_map.insert(r.bucket_epoch, r);
    }
    let mut req_map: HashMap<i64, i64> = HashMap::new();
    for r in req_rows {
        req_map.insert(r.bucket_epoch, r.ditolak_gerbang);
    }

    let start_epoch = (dari.timestamp().div_euclid(bucket_detik)) * bucket_detik;
    let end_epoch = sekarang_aligned(sampai, bucket_detik);
    let mut out = Vec::new();
    let mut cur = start_epoch;
    while cur <= end_epoch {
        let bucket_at = Utc.timestamp_opt(cur, 0).single().unwrap_or(dari);
        let lr = log_map.get(&cur);
        let ditolak = req_map.get(&cur).copied().unwrap_or(0);
        out.push(DashboardTitikWaktu {
            bucket_at,
            berhasil: lr.map_or(0, |r| r.berhasil),
            gagal_provider: lr.map_or(0, |r| r.gagal_provider),
            gagal_jaringan: lr.map_or(0, |r| r.gagal_jaringan),
            ditolak_gerbang: ditolak,
            latensi_p50_ms: lr.and_then(|r| r.p50_ms.map(|v| v.round() as i64)),
            latensi_p95_ms: lr.and_then(|r| r.p95_ms.map(|v| v.round() as i64)),
        });
        cur += bucket_detik;
    }
    Ok(out)
}

fn sekarang_aligned(sampai: DateTime<Utc>, bucket_detik: i64) -> i64 {
    let ts = sampai.timestamp().saturating_sub(1);
    (ts.div_euclid(bucket_detik)) * bucket_detik
}

struct PoolAgg {
    id: Uuid,
    nama: String,
    percobaan: i64,
    berhasil: i64,
    http_2xx: i64,
    http_4xx: i64,
    http_5xx: i64,
    tanpa_http: i64,
    latensi_p95_ms: Option<i64>,
    galat: Vec<DashboardGalat>,
    queued: i64,
    dispatched: i64,
    in_flight: i64,
    umur_tertua_detik: Option<f64>,
}

struct PoolLoad {
    semua_id: Vec<Uuid>,
    pools: Vec<PoolAgg>,
    tanpa_pool_queued: i64,
    tanpa_pool_dispatched: i64,
    tanpa_pool_in_flight: i64,
}

#[derive(sqlx::FromRow)]
struct PoolLogRow {
    upstream_pool_id: Uuid,
    percobaan: i64,
    berhasil: i64,
    http_2xx: i64,
    http_4xx: i64,
    http_5xx: i64,
    tanpa_http: i64,
    p95_ms: Option<f64>,
}

#[derive(sqlx::FromRow)]
struct PoolGalatRow {
    upstream_pool_id: Uuid,
    error_class: String,
    jumlah: i64,
}

#[derive(sqlx::FromRow)]
struct PoolAntreRow {
    upstream_pool_id: Option<Uuid>,
    queued: i64,
    dispatched: i64,
    in_flight: i64,
    umur_tertua_detik: Option<f64>,
}

async fn muat_pools(
    pool: &sqlx::PgPool,
    dari: DateTime<Utc>,
    sampai: DateTime<Utc>,
    f_client: Option<Uuid>,
    f_pool: Option<Uuid>,
    f_endpoint: Option<Uuid>,
) -> Result<PoolLoad, Galat> {
    let master: Vec<OpsiRow> = sqlx::query_as(
        "SELECT upstream_pool_id AS id, nama
           FROM upstream_pool
          WHERE ($1::uuid IS NULL OR upstream_pool_id = $1)
          ORDER BY nama, upstream_pool_id",
    )
    .bind(f_pool)
    .fetch_all(pool)
    .await
    .map_err(|e| galat_db_dasbor(&e))?;

    let log_rows: Vec<PoolLogRow> = sqlx::query_as(
        "SELECT upstream_pool_id,
                count(*)::bigint AS percobaan,
                count(*) FILTER (WHERE status_akses = 'berhasil')::bigint AS berhasil,
                count(*) FILTER (WHERE provider_http_status BETWEEN 200 AND 299)::bigint AS http_2xx,
                count(*) FILTER (WHERE provider_http_status BETWEEN 400 AND 499)::bigint AS http_4xx,
                count(*) FILTER (WHERE provider_http_status BETWEEN 500 AND 599)::bigint AS http_5xx,
                count(*) FILTER (WHERE provider_http_status IS NULL)::bigint AS tanpa_http,
                percentile_cont(0.95) WITHIN GROUP (ORDER BY duration_ms) FILTER (WHERE duration_ms IS NOT NULL)::float8 AS p95_ms
           FROM v_transaction_log_tersamar
          WHERE requested_at >= $1 AND requested_at < $2
            AND ($3::uuid IS NULL OR client_id = $3)
            AND ($4::uuid IS NULL OR upstream_pool_id = $4)
            AND ($5::uuid IS NULL OR downstream_endpoint_id = $5)
          GROUP BY upstream_pool_id",
    )
    .bind(dari)
    .bind(sampai)
    .bind(f_client)
    .bind(f_pool)
    .bind(f_endpoint)
    .fetch_all(pool)
    .await
    .map_err(|e| galat_db_dasbor(&e))?;

    let galat_rows: Vec<PoolGalatRow> = sqlx::query_as(
        "SELECT upstream_pool_id, error_class, count(*)::bigint AS jumlah
           FROM v_transaction_log_tersamar
          WHERE requested_at >= $1 AND requested_at < $2
            AND status_akses <> 'berhasil'
            AND error_class IS NOT NULL
            AND ($3::uuid IS NULL OR client_id = $3)
            AND ($4::uuid IS NULL OR upstream_pool_id = $4)
            AND ($5::uuid IS NULL OR downstream_endpoint_id = $5)
          GROUP BY upstream_pool_id, error_class",
    )
    .bind(dari)
    .bind(sampai)
    .bind(f_client)
    .bind(f_pool)
    .bind(f_endpoint)
    .fetch_all(pool)
    .await
    .map_err(|e| galat_db_dasbor(&e))?;

    let antre_rows: Vec<PoolAntreRow> = sqlx::query_as(
        "SELECT upstream_pool_id,
                count(*) FILTER (WHERE status = 'queued')::bigint AS queued,
                count(*) FILTER (WHERE status = 'dispatched')::bigint AS dispatched,
                count(*) FILTER (WHERE status = 'in_flight')::bigint AS in_flight,
                extract(epoch FROM ($1 - min(received_at) FILTER (WHERE status IN ('queued', 'dispatched'))))::float8 AS umur_tertua_detik
           FROM v_request_tersamar
          WHERE status IN ('queued', 'dispatched', 'in_flight')
            AND ($2::uuid IS NULL OR client_id = $2)
            AND ($3::uuid IS NULL OR upstream_pool_id = $3)
            AND ($4::uuid IS NULL OR downstream_endpoint_id = $4)
          GROUP BY upstream_pool_id",
    )
    .bind(sampai)
    .bind(f_client)
    .bind(f_pool)
    .bind(f_endpoint)
    .fetch_all(pool)
    .await
    .map_err(|e| galat_db_dasbor(&e))?;

    let mut log_map: HashMap<Uuid, PoolLogRow> = HashMap::new();
    for r in log_rows {
        log_map.insert(r.upstream_pool_id, r);
    }
    let mut galat_map: HashMap<Uuid, BTreeMap<&'static str, i64>> = HashMap::new();
    for r in galat_rows {
        if let Some(kelas) = parse_kelas_error(&r.error_class) {
            let nama = ErrorClass::dari_str(&r.error_class).map_or("lainnya", ErrorClass::as_str);
            let _ = kelas;
            *galat_map
                .entry(r.upstream_pool_id)
                .or_default()
                .entry(nama)
                .or_insert(0) += r.jumlah;
        }
    }
    let mut antre_map: HashMap<Uuid, PoolAntreRow> = HashMap::new();
    let mut tanpa_pool_queued = 0_i64;
    let mut tanpa_pool_dispatched = 0_i64;
    let mut tanpa_pool_in_flight = 0_i64;
    for r in antre_rows {
        match r.upstream_pool_id {
            Some(pid) => {
                antre_map.insert(pid, r);
            }
            None => {
                tanpa_pool_queued += r.queued;
                tanpa_pool_dispatched += r.dispatched;
                tanpa_pool_in_flight += r.in_flight;
            }
        }
    }

    let semua_id = master.iter().map(|m| m.id).collect();
    let pools = master
        .into_iter()
        .map(|m| {
            let lr = log_map.get(&m.id);
            let ar = antre_map.get(&m.id);
            let galat = galat_map
                .remove(&m.id)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|(k, jumlah)| {
                    parse_kelas_error(k).map(|error_class| DashboardGalat {
                        error_class,
                        jumlah,
                    })
                })
                .collect();
            PoolAgg {
                id: m.id,
                nama: m.nama,
                percobaan: lr.map_or(0, |r| r.percobaan),
                berhasil: lr.map_or(0, |r| r.berhasil),
                http_2xx: lr.map_or(0, |r| r.http_2xx),
                http_4xx: lr.map_or(0, |r| r.http_4xx),
                http_5xx: lr.map_or(0, |r| r.http_5xx),
                tanpa_http: lr.map_or(0, |r| r.tanpa_http),
                latensi_p95_ms: lr.and_then(|r| r.p95_ms.map(|v| v.round() as i64)),
                galat,
                queued: ar.map_or(0, |r| r.queued),
                dispatched: ar.map_or(0, |r| r.dispatched),
                in_flight: ar.map_or(0, |r| r.in_flight),
                umur_tertua_detik: ar.and_then(|r| r.umur_tertua_detik),
            }
        })
        .collect();

    Ok(PoolLoad {
        semua_id,
        pools,
        tanpa_pool_queued,
        tanpa_pool_dispatched,
        tanpa_pool_in_flight,
    })
}

#[derive(sqlx::FromRow)]
struct ClientRow {
    client_id: Uuid,
    client_nama: String,
    total: i64,
    gagal_upstream: i64,
    ditolak_gerbang: i64,
}

#[derive(sqlx::FromRow)]
struct HttpStatusRow {
    provider_http_status: Option<i32>,
    error_class: Option<String>,
    jumlah: i64,
}

#[derive(sqlx::FromRow)]
struct TolakRow {
    reject_reason: String,
    reject_http_status: Option<i32>,
    jumlah: i64,
}

async fn muat_rincian(
    pool: &sqlx::PgPool,
    dari: DateTime<Utc>,
    sampai: DateTime<Utc>,
    f_client: Option<Uuid>,
    f_pool: Option<Uuid>,
    f_endpoint: Option<Uuid>,
) -> Result<DashboardRincianMasalah, Galat> {
    let client_rows: Vec<ClientRow> = sqlx::query_as(
        "WITH log_c AS (
             SELECT client_id,
                    count(*)::bigint AS total_log,
                    count(*) FILTER (WHERE status_akses IS NOT NULL AND status_akses <> 'berhasil')::bigint AS gagal_upstream
               FROM v_transaction_log_tersamar
              WHERE requested_at >= $1 AND requested_at < $2
                AND ($3::uuid IS NULL OR client_id = $3)
                AND ($4::uuid IS NULL OR upstream_pool_id = $4)
                AND ($5::uuid IS NULL OR downstream_endpoint_id = $5)
              GROUP BY client_id
         ),
         req_c AS (
             SELECT client_id,
                    count(*)::bigint AS ditolak_gerbang
               FROM v_request_tersamar
              WHERE received_at >= $1 AND received_at < $2
                AND status = 'rejected'
                AND ($3::uuid IS NULL OR client_id = $3)
                AND ($4::uuid IS NULL OR upstream_pool_id = $4)
                AND ($5::uuid IS NULL OR downstream_endpoint_id = $5)
              GROUP BY client_id
         )
         SELECT c.client_id,
                c.nama AS client_nama,
                (coalesce(l.total_log, 0) + coalesce(r.ditolak_gerbang, 0))::bigint AS total,
                coalesce(l.gagal_upstream, 0)::bigint AS gagal_upstream,
                coalesce(r.ditolak_gerbang, 0)::bigint AS ditolak_gerbang
           FROM client c
           LEFT JOIN log_c l ON l.client_id = c.client_id
           LEFT JOIN req_c r ON r.client_id = c.client_id
          WHERE coalesce(l.gagal_upstream, 0) > 0 OR coalesce(r.ditolak_gerbang, 0) > 0
          ORDER BY (coalesce(l.gagal_upstream, 0) + coalesce(r.ditolak_gerbang, 0)) DESC, c.nama
          LIMIT 20",
    )
    .bind(dari)
    .bind(sampai)
    .bind(f_client)
    .bind(f_pool)
    .bind(f_endpoint)
    .fetch_all(pool)
    .await
    .map_err(|e| galat_db_dasbor(&e))?;

    let http_rows: Vec<HttpStatusRow> = sqlx::query_as(
        "SELECT provider_http_status, error_class, count(*)::bigint AS jumlah
           FROM v_transaction_log_tersamar
          WHERE requested_at >= $1 AND requested_at < $2
            AND status_akses IS NOT NULL AND status_akses <> 'berhasil'
            AND ($3::uuid IS NULL OR client_id = $3)
            AND ($4::uuid IS NULL OR upstream_pool_id = $4)
            AND ($5::uuid IS NULL OR downstream_endpoint_id = $5)
          GROUP BY provider_http_status, error_class
          ORDER BY jumlah DESC, provider_http_status NULLS LAST
          LIMIT 20",
    )
    .bind(dari)
    .bind(sampai)
    .bind(f_client)
    .bind(f_pool)
    .bind(f_endpoint)
    .fetch_all(pool)
    .await
    .map_err(|e| galat_db_dasbor(&e))?;

    let tolak_rows: Vec<TolakRow> = sqlx::query_as(
        "SELECT reject_reason, reject_http_status, count(*)::bigint AS jumlah
           FROM v_request_tersamar
          WHERE received_at >= $1 AND received_at < $2
            AND status = 'rejected'
            AND reject_reason IS NOT NULL
            AND ($3::uuid IS NULL OR client_id = $3)
            AND ($4::uuid IS NULL OR upstream_pool_id = $4)
            AND ($5::uuid IS NULL OR downstream_endpoint_id = $5)
          GROUP BY reject_reason, reject_http_status
          ORDER BY jumlah DESC, reject_reason
          LIMIT 20",
    )
    .bind(dari)
    .bind(sampai)
    .bind(f_client)
    .bind(f_pool)
    .bind(f_endpoint)
    .fetch_all(pool)
    .await
    .map_err(|e| galat_db_dasbor(&e))?;

    Ok(DashboardRincianMasalah {
        per_client: client_rows
            .into_iter()
            .map(|r| {
                let galat = r.gagal_upstream + r.ditolak_gerbang;
                let tingkat = if r.total > 0 {
                    ((galat as f64) * 1000.0 / (r.total as f64)).round() / 10.0
                } else {
                    0.0
                };
                DashboardMasalahClient {
                    client_id: r.client_id,
                    client_nama: r.client_nama,
                    total: r.total,
                    gagal_upstream: r.gagal_upstream,
                    ditolak_gerbang: r.ditolak_gerbang,
                    tingkat_galat_persen: tingkat,
                }
            })
            .collect(),
        per_status_http: http_rows
            .into_iter()
            .map(|r| DashboardMasalahHttp {
                provider_http_status: r.provider_http_status,
                error_class: r.error_class,
                jumlah: r.jumlah,
            })
            .collect(),
        per_alasan_tolak: tolak_rows
            .into_iter()
            .map(|r| DashboardMasalahTolak {
                reject_reason: r.reject_reason,
                reject_http_status: r.reject_http_status,
                jumlah: r.jumlah,
            })
            .collect(),
    })
}

#[derive(sqlx::FromRow)]
struct IsuRow {
    waktu: DateTime<Utc>,
    jenis: String,
    kode_transaksi: Option<Uuid>,
    queue_id: Uuid,
    client_id: Uuid,
    client_nama: String,
    endpoint_id: Uuid,
    upstream_pool_id: Option<Uuid>,
    upstream_pool_nama: Option<String>,
    http_status: Option<i32>,
    ringkasan_galat: String,
    duration_ms: Option<i32>,
    mode: String,
}

async fn muat_isu_terbaru(
    pool: &sqlx::PgPool,
    dari: DateTime<Utc>,
    sampai: DateTime<Utc>,
    f_client: Option<Uuid>,
    f_pool: Option<Uuid>,
    f_endpoint: Option<Uuid>,
) -> Result<Vec<DashboardMasalahItem>, Galat> {
    let rows: Vec<IsuRow> = sqlx::query_as(
        "SELECT waktu, jenis, kode_transaksi, queue_id, client_id, client_nama,
                endpoint_id, upstream_pool_id, upstream_pool_nama, http_status,
                ringkasan_galat, duration_ms, mode
           FROM (
             (
               SELECT l.requested_at AS waktu,
                      'upstream'::text AS jenis,
                      l.kode_transaksi AS kode_transaksi,
                      l.request_id AS queue_id,
                      l.client_id,
                      c.nama AS client_nama,
                      l.downstream_endpoint_id AS endpoint_id,
                      l.upstream_pool_id,
                      u.nama AS upstream_pool_nama,
                      l.provider_http_status AS http_status,
                      coalesce(l.error_class, l.status_akses, 'gagal') AS ringkasan_galat,
                      l.duration_ms,
                      coalesce(r.mode, 'sync') AS mode
                 FROM v_transaction_log_tersamar l
                 JOIN client c ON c.client_id = l.client_id
                 JOIN upstream_pool u ON u.upstream_pool_id = l.upstream_pool_id
                 LEFT JOIN v_request_tersamar r ON r.request_id = l.request_id
                WHERE l.requested_at >= $1 AND l.requested_at < $2
                  AND l.status_akses IS NOT NULL AND l.status_akses <> 'berhasil'
                  AND ($3::uuid IS NULL OR l.client_id = $3)
                  AND ($4::uuid IS NULL OR l.upstream_pool_id = $4)
                  AND ($5::uuid IS NULL OR l.downstream_endpoint_id = $5)
                ORDER BY l.requested_at DESC, l.request_id DESC
                LIMIT 30
             )
             UNION ALL
             (
               SELECT r.received_at AS waktu,
                      'gerbang'::text AS jenis,
                      NULL::uuid AS kode_transaksi,
                      r.request_id AS queue_id,
                      r.client_id,
                      c.nama AS client_nama,
                      r.downstream_endpoint_id AS endpoint_id,
                      r.upstream_pool_id,
                      u.nama AS upstream_pool_nama,
                      r.reject_http_status AS http_status,
                      coalesce(r.reject_reason, 'ditolak') AS ringkasan_galat,
                      NULL::integer AS duration_ms,
                      r.mode
                 FROM v_request_tersamar r
                 JOIN client c ON c.client_id = r.client_id
                 LEFT JOIN upstream_pool u ON u.upstream_pool_id = r.upstream_pool_id
                WHERE r.received_at >= $1 AND r.received_at < $2
                  AND r.status = 'rejected'
                  AND ($3::uuid IS NULL OR r.client_id = $3)
                  AND ($4::uuid IS NULL OR r.upstream_pool_id = $4)
                  AND ($5::uuid IS NULL OR r.downstream_endpoint_id = $5)
                ORDER BY r.received_at DESC, r.request_id DESC
                LIMIT 30
             )
           ) gabung
          ORDER BY waktu DESC, queue_id DESC
          LIMIT 30",
    )
    .bind(dari)
    .bind(sampai)
    .bind(f_client)
    .bind(f_pool)
    .bind(f_endpoint)
    .fetch_all(pool)
    .await
    .map_err(|e| galat_db_dasbor(&e))?;

    Ok(rows
        .into_iter()
        .map(|r| DashboardMasalahItem {
            waktu: r.waktu,
            jenis: if r.jenis == "gerbang" {
                JenisMasalahDashboard::Gerbang
            } else {
                JenisMasalahDashboard::Upstream
            },
            kode_transaksi: r.kode_transaksi,
            queue_id: r.queue_id,
            client_id: r.client_id,
            client_nama: r.client_nama,
            endpoint_id: r.endpoint_id,
            upstream_pool_id: r.upstream_pool_id,
            upstream_pool_nama: r.upstream_pool_nama,
            http_status: r.http_status,
            ringkasan_galat: r.ringkasan_galat,
            duration_ms: r.duration_ms,
            mode: r.mode,
        })
        .collect())
}

#[derive(sqlx::FromRow)]
struct WebhookRow {
    terkirim: i64,
    gagal_http: i64,
    gagal_jaringan: i64,
    ditolak_allowlist: i64,
    gagal_internal: i64,
}

async fn muat_webhook(
    pool: &sqlx::PgPool,
    dari: DateTime<Utc>,
    sampai: DateTime<Utc>,
    f_client: Option<Uuid>,
) -> Result<DashboardWebhook, Galat> {
    let row: WebhookRow = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE hasil = 'terkirim')::bigint AS terkirim,
                count(*) FILTER (WHERE hasil = 'gagal_http')::bigint AS gagal_http,
                count(*) FILTER (WHERE hasil = 'gagal_jaringan')::bigint AS gagal_jaringan,
                count(*) FILTER (WHERE hasil = 'ditolak_allowlist')::bigint AS ditolak_allowlist,
                count(*) FILTER (WHERE hasil = 'gagal_internal')::bigint AS gagal_internal
           FROM webhook_log
          WHERE sent_at >= $1 AND sent_at < $2
            AND ($3::uuid IS NULL OR client_id = $3)",
    )
    .bind(dari)
    .bind(sampai)
    .bind(f_client)
    .fetch_one(pool)
    .await
    .map_err(|e| galat_db_dasbor(&e))?;

    Ok(DashboardWebhook {
        terkirim: Some(row.terkirim),
        gagal_http: Some(row.gagal_http),
        gagal_jaringan: Some(row.gagal_jaringan),
        ditolak_allowlist: Some(row.ditolak_allowlist),
        gagal_internal: Some(row.gagal_internal),
    })
}

#[derive(sqlx::FromRow)]
struct BalikanRow {
    tertunda: i64,
    gagal_permanen: i64,
}

async fn muat_data_balikan(
    pool: &sqlx::PgPool,
    dari: DateTime<Utc>,
    sampai: DateTime<Utc>,
) -> Result<DashboardDataBalikan, Galat> {
    let row: BalikanRow = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE status = 'disusun')::bigint AS tertunda,
                count(*) FILTER (WHERE status = 'gagal_permanen' AND jadwal_kirim_at >= $1 AND jadwal_kirim_at < $2)::bigint AS gagal_permanen
           FROM data_balikan_batch",
    )
    .bind(dari)
    .bind(sampai)
    .fetch_one(pool)
    .await
    .map_err(|e| galat_db_dasbor(&e))?;

    Ok(DashboardDataBalikan {
        tertunda: Some(row.tertunda),
        gagal_permanen: Some(row.gagal_permanen),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameter_jendela_lima_rentang_sesuai_rencana() {
        assert_eq!(
            RentangDashboard::LimaBelasMenit.parameter_jendela(),
            (900, 60)
        );
        assert_eq!(RentangDashboard::SatuJam.parameter_jendela(), (3600, 120));
        assert_eq!(RentangDashboard::EnamJam.parameter_jendela(), (21_600, 900));
        assert_eq!(
            RentangDashboard::DuaPuluhEmpatJam.parameter_jendela(),
            (86_400, 3600)
        );
        assert_eq!(
            RentangDashboard::TujuhHari.parameter_jendela(),
            (604_800, 21_600)
        );
    }

    #[test]
    fn prometheus_klien_menolak_url_tak_sah() {
        assert!(PrometheusKlien::dari_url("http://prometheus:9090").is_ok());
        assert!(PrometheusKlien::dari_url("https://prom.internal/pr").is_ok());
        assert!(PrometheusKlien::dari_url("ftp://prometheus").is_err());
        assert!(PrometheusKlien::dari_url("bukan url").is_err());
        assert!(PrometheusKlien::dari_url("http://user:pw@prometheus:9090").is_err());
    }
}
