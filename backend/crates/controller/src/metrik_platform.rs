//! Job `metrik_platform` (ADR-0001 5a.9, ADR-0006 sections 7 and 11): exports
//! the platform gauges that no request path updates by itself.
//!
//! | Gauge | Source |
//! |---|---|
//! | `poolrouter_antrean_kedalaman{upstream_pool_id,status}` | `request` rows `queued`, `dispatched`, `in_flight` |
//! | `poolrouter_antrean_umur_tertua_seconds{upstream_pool_id}` | oldest `received_at` among `queued` and `dispatched` (the set the TTL sweeper watches, K-18) |
//! | `poolrouter_kredensial_sisa_hari{client_id}` | `fn_kredensial_kedaluwarsa_terdekat()` (earliest expiry of the client's active credentials) minus now |
//! | `poolrouter_admin_mfa_aktif` | `fn_admin_mfa_aktif()` (platform admins with confirmed TOTP) |
//! | `poolrouter_admin_auditor_aktif` | `fn_admin_auditor_aktif()` (auditor grants that count now: active user, not revoked, not expired) |
//! | `poolrouter_admin_auditor_tanpa_batas` | the same function, grants without `berlaku_sampai`; a number only in `poc` (where R-12 requires an expiry), `NaN` elsewhere |
//! | `poolrouter_ambang_alert{nama}` | `konfigurasi_platform` keys `ambang_alert.*`, default when a row is missing |
//! | `poolrouter_akun_keadaan{upstream_pool_id,keadaan}` | `pr:sehat:{<pool>}` in Redis ([`KuotaStore::baca_sehat`]), one 0/1 series per state, every upstream pool |
//! | `poolrouter_rute_akun_tersedia{downstream_pool_id}` | the same health read over the active routes (route switch on, account active, downstream pool active): how many accounts can take a request now ([`akun_tersedia`]); `NaN` unless the pool has two or more active routes |
//!
//! The two health gauges need Redis ([`MetrikPlatform::dengan_redis`]). A cycle that cannot read Redis publishes `NaN` for them
//! and still refreshes everything else, but the cycle publishes once, after the Redis step: an unreachable Redis delays that
//! publish by the connection attempt plus at most one 250 ms read (the rest of the reads are skipped), and a PostgreSQL error in the health queries fails
//! the whole cycle like any other query. Only a downstream pool with two or more
//! active routes reports availability: a pool with one active route runs the F0 scripts that never read health (ADR-0014 D4
//! butir 5), so an open breaker there blocks nothing and must not raise `PoolRouterSemuaAkunTerbuka`.
//!
//! Like the DLQ job it runs only on the leader (the scheduler checks the lock
//! before every cycle). A deposed leader keeps its recorder, which keeps the last
//! value of every gauge, so the job retracts them when the scheduler reports the
//! lock lost ([`Pekerjaan::bukan_leader`]): every series it published becomes
//! `NaN`, and `poolrouter_controller_leader` goes to 0 (set by the scheduler).
//! Prometheus rules and the dashboard read the job gauges only from the instance
//! that reports leader 1, so one source counts at a time even while the old
//! process has not restarted. One query failing fails the cycle and leaves every
//! gauge at its last value: an old number is more honest than a half-updated set. Names, labels and the closed `status` set
//! live in `poolrouter_core::platform_metrik`. Only counts, ages and UUIDs are
//! read; no column of `request` that holds a payload, and no NIK.

use chrono::{DateTime, Utc};
use poolrouter_core::ambang::{AmbangAlertNama, PREFIX_KUNCI, SEMUA};
use poolrouter_core::kuota::store::KuotaStore;
use poolrouter_core::kuota::sumber_pg::sql_pool_antre;
use poolrouter_core::platform_metrik::{
    AkunSehat, AntreanPool, KredensialClient, RuteTersedia, SnapshotPlatform, kosongkan, publikasi,
};
use poolrouter_core::rute::sehat::{KeadaanAkun, StatusSehat};
use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use uuid::Uuid;

use crate::jadwal::Pekerjaan;
use crate::leader::KotakFutur;

/// A request that was never dispatched has no `upstream_pool_id` yet (EN-04), so
/// its pool is derived with the same fragment as the Redis `antre` counter, the
/// dispatcher and the sweeper (`sql_pool_antre`); the gauge and the counter then
/// agree on which pool a waiting request belongs to. The two inner selects keep
/// the predicates equal to the partial indexes `request_menunggu_upool_idx`
/// (`status IN ('queued','dispatched')`) and `request_inflight_idx`
/// (`status = 'in_flight'`), so a cycle never scans the whole table.
fn sql_antrean() -> String {
    format!(
        "SELECT p.upstream_pool_id,
       coalesce(m.queued, 0)::bigint AS queued,
       coalesce(m.dispatched, 0)::bigint AS dispatched,
       coalesce(j.in_flight, 0)::bigint AS in_flight,
       coalesce(m.umur, 0)::float8 AS umur
  FROM upstream_pool p
  LEFT JOIN (SELECT {pool} AS upstream_pool_id,
                    count(*) FILTER (WHERE r.status = 'queued') AS queued,
                    count(*) FILTER (WHERE r.status = 'dispatched') AS dispatched,
                    greatest(extract(epoch FROM ($1::timestamptz - min(r.received_at))), 0)::float8 AS umur
               FROM request r WHERE r.status IN ('queued', 'dispatched') GROUP BY 1) m
         ON m.upstream_pool_id = p.upstream_pool_id
  LEFT JOIN (SELECT r.upstream_pool_id, count(*) AS in_flight
               FROM request r WHERE r.status = 'in_flight' GROUP BY r.upstream_pool_id) j
         ON j.upstream_pool_id = p.upstream_pool_id
 ORDER BY p.upstream_pool_id",
        pool = sql_pool_antre()
    )
}

// Every client is listed, active or not, so a series that stops counting is overwritten with NaN instead of
// keeping its last number. pr_controller cannot read `kedaluwarsa_at` (contract 8.1b); the SECURITY DEFINER
// function returns only the earliest expiry of the client's active credentials.
const SQL_KREDENSIAL: &str = "\
SELECT client_id,
       (extract(epoch FROM (kedaluwarsa_terdekat - $1::timestamptz)) / 86400.0)::float8 AS sisa_hari
  FROM fn_kredensial_kedaluwarsa_terdekat()
 ORDER BY client_id";

/// Reads everything the gauges need, in one pass. `auditor_batas_wajib`: the environment requires an auditor grant to expire
/// (`poc`), so the count of grants without an expiry is a number; otherwise it is left out (`None`, published as `NaN`).
pub async fn kumpulkan(
    pool: &PgPool,
    sekarang: DateTime<Utc>,
    auditor_batas_wajib: bool,
) -> Result<SnapshotPlatform, String> {
    let antrean =
        sqlx::query_as::<_, (Uuid, i64, i64, i64, f64)>(sqlx::AssertSqlSafe(sql_antrean()))
            .bind(sekarang)
            .fetch_all(pool)
            .await
            .map_err(|e| format!("baca antrean: {e}"))?
            .into_iter()
            .map(
                |(upstream_pool_id, queued, dispatched, in_flight, umur)| AntreanPool {
                    upstream_pool_id,
                    queued: queued.max(0) as u64,
                    dispatched: dispatched.max(0) as u64,
                    in_flight: in_flight.max(0) as u64,
                    umur_tertua_detik: umur,
                },
            )
            .collect();

    let kredensial = sqlx::query_as::<_, (Uuid, Option<f64>)>(SQL_KREDENSIAL)
        .bind(sekarang)
        .fetch_all(pool)
        .await
        .map_err(|e| format!("baca kredensial: {e}"))?
        .into_iter()
        .map(|(client_id, sisa_hari)| KredensialClient {
            client_id,
            sisa_hari,
        })
        .collect();

    let admin: i32 = sqlx::query_scalar("SELECT fn_admin_mfa_aktif()")
        .fetch_one(pool)
        .await
        .map_err(|e| format!("hitung admin ber-MFA: {e}"))?;

    let (auditor_aktif, auditor_tanpa_batas): (i32, i32) =
        sqlx::query_as("SELECT aktif, tanpa_batas FROM fn_admin_auditor_aktif()")
            .fetch_one(pool)
            .await
            .map_err(|e| format!("hitung auditor aktif: {e}"))?;

    let baris: Vec<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT kunci, nilai FROM konfigurasi_platform WHERE starts_with(kunci, $1)",
    )
    .bind(PREFIX_KUNCI)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("baca ambang alert: {e}"))?;

    Ok(SnapshotPlatform {
        antrean,
        kredensial,
        akun: Vec::new(),
        rute_tersedia: Vec::new(),
        admin_mfa_aktif: u64::try_from(admin).unwrap_or(0),
        auditor_aktif: u64::try_from(auditor_aktif).unwrap_or(0),
        auditor_tanpa_batas: auditor_batas_wajib
            .then(|| u64::try_from(auditor_tanpa_batas).unwrap_or(0)),
        ambang: ambang_dari_baris(&baris),
    })
}

/// One Redis read of an account's health; the same 250 ms bound as the other best-effort Redis calls (section 5a.4).
const BATAS_REDIS: Duration = Duration::from_millis(250);

/// Every upstream pool, so a pool that left the set is overwritten instead of keeping its last number.
const SQL_AKUN: &str = "SELECT upstream_pool_id FROM upstream_pool ORDER BY upstream_pool_id";

/// Every downstream pool with the accounts of its active routes: route switch on (`r.aktif`), account active, downstream
/// pool active (ADR-0014 D1 butir 4). A pool without an active route comes back once with a NULL account.
const SQL_RUTE_AKTIF: &str = "\
SELECT d.downstream_pool_id, rt.upstream_pool_id
  FROM downstream_pool d
  LEFT JOIN (SELECT r.downstream_pool_id, r.upstream_pool_id
               FROM downstream_pool_rute r
               JOIN upstream_pool u ON u.upstream_pool_id = r.upstream_pool_id
              WHERE r.aktif AND u.aktif) rt
         ON rt.downstream_pool_id = d.downstream_pool_id AND d.aktif
 ORDER BY d.downstream_pool_id, rt.upstream_pool_id";

/// Whether an account can take a request now, read the way the token gate reads its state (ADR-0014 D4 butir 2): closed
/// accounts and half-open ones count; a resting account counts once its rest is over, and an open one once its pause is over
/// (the next request is the probe). The stored state alone would keep an idle pool at 0 until the key's one-hour TTL runs out,
/// because a rest or an open breaker is not cleared by the clock, only by traffic.
pub fn akun_tersedia(s: &StatusSehat, sekarang: DateTime<Utc>) -> bool {
    match s.keadaan {
        KeadaanAkun::Tertutup | KeadaanAkun::SetengahTerbuka => true,
        KeadaanAkun::Istirahat | KeadaanAkun::Terbuka => s.sampai.is_none_or(|t| t <= sekarang),
    }
}

/// `poolrouter_rute_akun_tersedia` per downstream pool. `NaN` (`None`) unless the pool has two or more active routes, and
/// when any of those accounts could not be read: a partial count would read as a fact.
pub fn hitung_tersedia(
    rute: &[(Uuid, Vec<Uuid>)],
    sehat: &HashMap<Uuid, Option<StatusSehat>>,
    sekarang: DateTime<Utc>,
) -> Vec<RuteTersedia> {
    rute.iter()
        .map(|(downstream_pool_id, akun)| {
            let jumlah = if akun.len() < 2 {
                None
            } else {
                akun.iter()
                    .map(|a| sehat.get(a).and_then(Option::as_ref))
                    .try_fold(0u32, |n, s| {
                        s.map(|s| n + u32::from(akun_tersedia(s, sekarang)))
                    })
            };
            RuteTersedia {
                downstream_pool_id: *downstream_pool_id,
                jumlah,
            }
        })
        .collect()
}

/// Reads PostgreSQL for the account and route lists and Redis for each account's health. `kuota` is `None` when Redis could
/// not be reached this cycle: every health series is then `NaN`. After the first failed read the rest are skipped, so a dead
/// Redis costs one 250 ms wait, not one per account.
pub async fn kumpulkan_sehat<K: KuotaStore>(
    pool: &PgPool,
    kuota: Option<&K>,
    sekarang: DateTime<Utc>,
) -> Result<(Vec<AkunSehat>, Vec<RuteTersedia>), String> {
    let akun: Vec<Uuid> = sqlx::query_scalar(SQL_AKUN)
        .fetch_all(pool)
        .await
        .map_err(|e| format!("baca upstream pool: {e}"))?;
    let baris: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(SQL_RUTE_AKTIF)
        .fetch_all(pool)
        .await
        .map_err(|e| format!("baca rute aktif: {e}"))?;
    let mut rute: Vec<(Uuid, Vec<Uuid>)> = Vec::new();
    for (downstream_pool_id, upstream_pool_id) in baris {
        if rute.last().is_none_or(|(id, _)| *id != downstream_pool_id) {
            rute.push((downstream_pool_id, Vec::new()));
        }
        if let (Some(u), Some((_, daftar))) = (upstream_pool_id, rute.last_mut()) {
            daftar.push(u);
        }
    }

    let mut sehat: HashMap<Uuid, Option<StatusSehat>> = HashMap::with_capacity(akun.len());
    let mut redis_gagal = kuota.is_none();
    for id in &akun {
        let status = match kuota {
            Some(k) if !redis_gagal => {
                match tokio::time::timeout(BATAS_REDIS, k.baca_sehat(&id.to_string())).await {
                    Ok(Ok(s)) => Some(s),
                    Ok(Err(e)) => {
                        tracing::warn!(upstream_pool_id = %id, galat = %e, "metrik_platform: kesehatan akun tidak terbaca");
                        redis_gagal = true;
                        None
                    }
                    Err(_) => {
                        tracing::warn!(upstream_pool_id = %id, "metrik_platform: kesehatan akun melewati 250 ms");
                        redis_gagal = true;
                        None
                    }
                }
            }
            _ => None,
        };
        sehat.insert(*id, status);
    }
    let tersedia = hitung_tersedia(&rute, &sehat, sekarang);
    let akun = akun
        .into_iter()
        .map(|id| AkunSehat {
            upstream_pool_id: id,
            keadaan: sehat.get(&id).and_then(Option::as_ref).map(|s| s.keadaan),
        })
        .collect();
    Ok((akun, tersedia))
}

/// All five thresholds, always: a stored value when it is a number, the
/// default otherwise (a missing row, or a value the trigger would have refused).
/// Unknown `ambang_alert.*` keys are skipped, so the label set stays closed.
fn ambang_dari_baris(baris: &[(String, serde_json::Value)]) -> Vec<(AmbangAlertNama, f64)> {
    SEMUA
        .into_iter()
        .map(|nama| {
            let kunci = nama.kunci();
            let tersimpan = baris
                .iter()
                .find(|(k, _)| *k == kunci)
                .and_then(|(_, v)| v.as_f64());
            (nama, tersimpan.unwrap_or(nama.aturan().bawaan))
        })
        .collect()
}

pub struct MetrikPlatform {
    pool: PgPool,
    /// Where account health lives. `None`: the two route-health gauges are not published (tests and tools without Redis).
    redis: Option<redis::Client>,
    /// `poc`: an auditor grant must expire, so grants without an expiry are counted.
    auditor_batas_wajib: bool,
    /// What the last successful cycle published: the label sets to overwrite with
    /// `NaN` when the lock is lost.
    terakhir: Mutex<Option<SnapshotPlatform>>,
}

impl MetrikPlatform {
    pub fn baru(pool: PgPool) -> Self {
        Self {
            pool,
            redis: None,
            auditor_batas_wajib: false,
            terakhir: Mutex::new(None),
        }
    }

    /// Publish `poolrouter_akun_keadaan` and `poolrouter_rute_akun_tersedia` from the account health in this Redis.
    #[must_use]
    pub fn dengan_redis(mut self, klien: redis::Client) -> Self {
        self.redis = Some(klien);
        self
    }

    /// Count the auditor grants without an expiry (set for the `poc` environment, R-12).
    #[must_use]
    pub fn dengan_auditor_batas_wajib(mut self, wajib: bool) -> Self {
        self.auditor_batas_wajib = wajib;
        self
    }
}

impl Pekerjaan for MetrikPlatform {
    fn nama(&self) -> &'static str {
        "metrik_platform"
    }

    /// Always `true`: a cycle that got this far refreshed every gauge.
    fn jalankan(&self, sekarang: DateTime<Utc>) -> KotakFutur<'_, Result<bool, String>> {
        Box::pin(async move {
            let mut snapshot = kumpulkan(&self.pool, sekarang, self.auditor_batas_wajib).await?;
            if let Some(klien) = &self.redis {
                let kuota = crate::kuota_redis(klien).await;
                let (akun, rute_tersedia) =
                    kumpulkan_sehat(&self.pool, kuota.as_ref(), sekarang).await?;
                snapshot.akun = akun;
                snapshot.rute_tersedia = rute_tersedia;
            }
            publikasi(&snapshot);
            *self.terakhir.lock().unwrap_or_else(PoisonError::into_inner) = Some(snapshot);
            Ok(true)
        })
    }

    fn bukan_leader(&self) {
        let terakhir = self
            .terakhir
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(snapshot) = terakhir {
            kosongkan(&snapshot);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn status(keadaan: KeadaanAkun, sampai: Option<DateTime<Utc>>) -> StatusSehat {
        StatusSehat {
            keadaan,
            sampai,
            alasan: None,
            gagal_beruntun: 0,
        }
    }

    /// The same reading as the token gate (`potongan/sehat.lua`): a rest or an open pause that is over no longer keeps the
    /// account out, so an idle pool does not read 0 until the key's TTL.
    #[test]
    fn akun_tersedia_mengikuti_gerbang_token() {
        let t = Utc::now();
        let nanti = Some(t + chrono::Duration::seconds(30));
        let lalu = Some(t - chrono::Duration::seconds(30));
        for (s, harap) in [
            (status(KeadaanAkun::Tertutup, None), true),
            (status(KeadaanAkun::SetengahTerbuka, None), true),
            (status(KeadaanAkun::Istirahat, nanti), false),
            (status(KeadaanAkun::Istirahat, lalu), true),
            (status(KeadaanAkun::Terbuka, nanti), false),
            (status(KeadaanAkun::Terbuka, lalu), true),
        ] {
            assert_eq!(akun_tersedia(&s, t), harap, "{s:?}");
        }
    }

    #[test]
    fn rute_tersedia_hanya_untuk_dua_rute_aktif_atau_lebih_dan_nan_bila_ada_yang_tak_terbaca() {
        let t = Utc::now();
        let id = Uuid::from_u128;
        let nanti = Some(t + chrono::Duration::seconds(60));
        let (a, b, c) = (id(1), id(2), id(3));
        let sehat: HashMap<Uuid, Option<StatusSehat>> = HashMap::from([
            (a, Some(status(KeadaanAkun::Terbuka, nanti))),
            (b, Some(status(KeadaanAkun::Istirahat, nanti))),
            (c, Some(status(KeadaanAkun::Tertutup, None))),
            (id(4), None),
        ]);
        let rute = vec![
            (id(10), vec![a, b]),       // both out: 0
            (id(11), vec![a, c]),       // one left: 1
            (id(12), vec![a]),          // one active route: no health to report
            (id(13), vec![]),           // no active route
            (id(14), vec![a, id(4)]),   // one account unreadable
            (id(15), vec![a, id(999)]), // an account the read did not list
        ];
        let jumlah: Vec<Option<u32>> = hitung_tersedia(&rute, &sehat, t)
            .into_iter()
            .map(|r| r.jumlah)
            .collect();
        assert_eq!(
            jumlah,
            [Some(0), Some(1), None, None, None, None],
            "{jumlah:?}"
        );
    }

    #[test]
    fn ambang_memakai_nilai_tersimpan_lalu_bawaan() {
        let baris = vec![
            ("ambang_alert.kuota_peringatan".to_owned(), json!(0.7)),
            ("ambang_alert.dlq_pesan".to_owned(), json!("bukan angka")),
            ("ambang_alert.tidak_dikenal".to_owned(), json!(5)),
            ("prioritas_maks".to_owned(), json!(5)),
        ];
        let ambang = ambang_dari_baris(&baris);
        assert_eq!(ambang.len(), 5, "selalu lima ambang, kunci asing diabaikan");
        let nilai = |n| ambang.iter().find(|(x, _)| *x == n).unwrap().1;
        assert_eq!(nilai(AmbangAlertNama::KuotaPeringatan), 0.7);
        assert_eq!(nilai(AmbangAlertNama::DlqPesan), 0.0);
        assert_eq!(nilai(AmbangAlertNama::KuotaKritis), 0.95);
        assert_eq!(nilai(AmbangAlertNama::KredensialSisaHari), 30.0);
        assert_eq!(nilai(AmbangAlertNama::AdminMfaAktifMin), 2.0);
    }
}
