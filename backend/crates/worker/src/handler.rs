//! Alur satu pesan `request_id` (ADR-0001 bagian 3, 3a.4, 4, 5, 5a.1–5a.4;
//! spec `f0-controller-worker` AC-12..AC-18).
//!
//! Urutan, dan alasannya:
//!
//! 1. Baca request dan konfigurasi tanpa kunci. Request yang bukan
//!    `dispatched` (duplikat, sudah dibatalkan, terminal) di-ack tanpa
//!    panggilan dan tanpa baris log (T-01, T-03).
//! 2. Buka secret, buat `kode_transaksi` UUIDv7, render template ganda, hitung
//!    periode kuota. Semua langkah yang bisa gagal (`Err`) ada di sini, sebelum
//!    efek samping pertama.
//! 3. `slot_klaim.lua` (D1.5): perpanjang slot milik percobaan ini dan
//!    kurangi `antre`. Slot hilang atau Redis gagal → ack tanpa menulis apa
//!    pun; reconciler mengembalikan request ke `queued`.
//! 4. Satu transaksi: compare-and-set `dispatched → in_flight` dengan predikat
//!    keenam entitas aktif dibaca dari tabel (gerbang §3a.4) + history +
//!    insert `transaction_log` (`status_akses` NULL) + `attempt_count + 1`.
//!    Nol baris → gerbang: transisi K-20 bila entitas nonaktif, selain itu ack.
//! 5. `attempts_tambah.lua` dengan `requested_at` yang sama (batas 250 ms).
//!    Gagal, timeout, atau slot kedaluwarsa → upstream TIDAK dipanggil; baris
//!    log dibiarkan untuk reconciler (§5a.4).
//! 6. Panggilan upstream lewat [`PemanggilProvider`].
//! 7. Satu transaksi: lengkapi log (`WHERE status_akses IS NULL`) + status
//!    final atau `queued` (`WHERE status = 'in_flight'`) + `webhook_status`.
//! 8. Retry: `antre` naik satu lagi (klaim slot di langkah 3 sudah
//!    menguranginya, sedangkan request kembali `queued`; AC-25, CW3).
//!    `slot_lepas.lua`, lalu ack.
//!
//! Pemetaan ke port antrean: setiap hasil sesudah commit PostgreSQL adalah
//! `Ok` (ack). `Err` hanya untuk kegagalan sebelum commit apa pun (database
//! tidak terjangkau, konfigurasi rusak); adapter antrean (ARC-68) yang
//! memutuskan requeue atau DLQ.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use poolrouter_adapter_provider::client::Allowlist;
use poolrouter_core::kuota::metrik;
use poolrouter_core::kuota::pemulihan::member_slot;
use poolrouter_core::kuota::store::{
    AsalLepas, HasilKlaim, HasilTambah, KonteksKuota, KuotaStore, ModeJendela,
};
use poolrouter_core::kuota::sumber_pg::periode_dari_baris;
use poolrouter_core::queue::QueueError;
use poolrouter_core::retry::{KebijakanBackoff, SumberAcakBackoff};
use poolrouter_core::rute::metrik::akun_transisi;
use poolrouter_core::rute::sehat::{CacheKonfigurasiSehat, jitter_permil, kelas_sehat};
use poolrouter_core::secret::Brankas;
use poolrouter_core::secret_akun::buka_secret_akun;
use poolrouter_core::upstream_metrik::{StatusAkses, upstream_attempt};
use serde_json::Value;
use sqlx::postgres::PgRow;
use sqlx::types::Json;
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

use crate::keputusan::{self, Akhir, StatusFinal};
use crate::render;
use crate::upstream::{PemanggilProvider, PermintaanKabel};

/// Batas setiap perintah Redis (ADR-0001 bagian 5a.4). Timeout = Redis tidak
/// tersedia (fail-closed).
pub const BATAS_REDIS: Duration = Duration::from_millis(250);

/// Timeout total upstream bila `parameter_dispatch.timeout_total_upstream_detik`
/// tidak diisi (ADR-0001 bagian 5a.4: 20 s). Satu nilai dengan jalur sync dan
/// rebuild, dari `core` (ARC-241).
pub use poolrouter_core::kuota::sumber_pg::TIMEOUT_UPSTREAM_BAWAAN_DETIK;

/// TTL slot = timeout total upstream + 60 s (§5a.1 butir 5).
const TTL_SLOT_TAMBAHAN_DETIK: i64 = 60;

/// Apa yang terjadi pada satu pesan. Dipakai log dan uji; semua varian adalah
/// ack bagi antrean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hasil {
    /// Request tidak ada atau bukan `dispatched`: tanpa panggilan, tanpa log.
    BukanDispatched,
    /// Slot percobaan tidak ada, kedaluwarsa, atau Redis gagal sebelum CAS.
    SlotTidakTersedia,
    /// Gerbang dispatch menutup request (`cancelled` atau `failed`).
    Gerbang {
        status: &'static str,
        alasan: String,
    },
    /// CAS nol baris dan tidak ada entitas nonaktif: pihak lain menang.
    KalahCas,
    /// Log sudah commit, tetapi INCR `attempts` gagal/timeout atau slot
    /// kedaluwarsa: upstream tidak dipanggil, log untuk reconciler.
    TanpaPanggilan,
    Done,
    Gagal(&'static str),
    Retry(DateTime<Utc>),
    /// Reconciler sudah menutup percobaan ini; hasil terlambat dibuang (T-06).
    HasilTerlambat,
    /// Akun request dinonaktifkan (K-20) selagi downstream pool punya rute aktif lain: request kembali `queued`, tanpa
    /// panggilan dan tanpa baris log (ADR-0014 D14 butir 3).
    Dipindah,
}

/// Ekspresi `webhook_status` untuk transisi terminal (ADR-0001 §4.1, §3a.5):
/// `menunggu` bila `client_webhook.aktif`, selain itu `tidak_dikirim`. Anak
/// blend selalu `tidak_dikirim` (F3, BL-03).
macro_rules! status_webhook {
    () => {
        "CASE WHEN r.blend_id IS NULL AND coalesce((SELECT w.aktif FROM client_webhook w \
         WHERE w.client_id = r.client_id), false) THEN 'menunggu' ELSE 'tidak_dikirim' END"
    };
}

const SQL_BACA: &str = "SELECT r.status, r.mode, r.attempt_count, r.client_id, \
        r.downstream_endpoint_id, r.downstream_pool_id, r.provider_id, r.upstream_pool_id, \
        r.input_payload, r.ttl_expires_at, \
        u.batas_percobaan, u.retry_backoff_base_detik, u.retry_backoff_cap_detik, \
        floor(u.kuota_harian * (1 - u.margin_kuota))::bigint AS kuota_efektif, \
        u.jendela_kuota, u.parameter_dispatch, \
        u.reset_kuota_jam, u.reset_kuota_zona, u.reset_kuota_berlaku_mulai, \
        u.reset_kuota_jam_berikut, u.reset_kuota_zona_berikut, \
        p.wajib_log_nik, pv.versi AS provider_versi, pv.log_mode AS log_mode_provider, \
        pv.dokumen AS dokumen_provider, \
        coalesce(ev.versi, r.endpoint_config_version) AS endpoint_versi, \
        ev.log_mode AS log_mode_endpoint, ev.dokumen AS dokumen_endpoint, \
        EXISTS (SELECT 1 FROM downstream_pool_rute r2 \
                  JOIN upstream_pool u2 ON u2.upstream_pool_id = r2.upstream_pool_id \
                 WHERE r2.downstream_pool_id = r.downstream_pool_id \
                   AND r2.upstream_pool_id <> r.upstream_pool_id \
                   AND r2.aktif AND u2.aktif) AS ada_rute_lain \
   FROM request r \
   JOIN upstream_pool u ON u.upstream_pool_id = r.upstream_pool_id \
   JOIN provider p ON p.provider_id = r.provider_id \
   JOIN downstream_endpoint e ON e.downstream_endpoint_id = r.downstream_endpoint_id \
   LEFT JOIN provider_config_versi pv \
          ON pv.provider_id = p.provider_id AND pv.versi = p.config_versi_aktif \
   LEFT JOIN endpoint_config_versi ev \
          ON ev.downstream_endpoint_id = e.downstream_endpoint_id AND ev.versi = e.config_versi_aktif \
  WHERE r.request_id = $1";

/// Gerbang dispatch (§3a.4 butir 1): predikat keenam entitas aktif dibaca dari
/// tabel di transaksi yang sama, lewat fungsi yang juga dipakai penyapu.
///
/// ADR-0014 D14 butir 3: the gate function no longer names an inactive account when the request can move to another active
/// route, so the CAS also asks that the account of the request is active. An inactive account is never called.
///
/// The CAS also binds the account the message was read for (`$4`, the pool of step 1). After K-20 re-queues a request the
/// dispatcher can send it to another account with the same `attempt_count`; a worker still holding the old message must lose
/// here, not claim the old account's slot and call a deactivated account with its secret (ADR-0014 D14 butir 3).
const SQL_CAS: &str = "UPDATE request \
    SET status = 'in_flight', attempt_count = attempt_count + 1, \
        first_attempt_at = coalesce(first_attempt_at, $3) \
  WHERE request_id = $1 AND status = 'dispatched' AND attempt_count = $2 \
    AND upstream_pool_id = $4 \
    AND NOT EXISTS (SELECT 1 FROM fn_entitas_nonaktif_pertama($1)) \
    AND EXISTS (SELECT 1 FROM upstream_pool u \
                 WHERE u.upstream_pool_id = request.upstream_pool_id AND u.aktif)";

/// The account was deactivated between the claim and the CAS, and the downstream pool has another active route: the request
/// goes back to `queued` instead of being closed (ADR-0014 D14 butir 3). Compare-and-set on `dispatched` and the attempt count,
/// so it cannot race the sweeper or the mass action into a second transition; an entity that closes (client, endpoint, ...)
/// is handled before this statement is reached.
const SQL_GERBANG_PINDAH: &str = "UPDATE request r SET status = 'queued' \
  WHERE r.request_id = $1 AND r.status = 'dispatched' AND r.attempt_count = $2 AND r.upstream_pool_id = $3 \
    AND NOT EXISTS (SELECT 1 FROM fn_entitas_nonaktif_pertama($1)) \
    AND fn_upstream_bisa_pindah($1) \
 RETURNING r.upstream_pool_id AS objek";

/// The mass action (`fn_nonaktifkan_entitas`) already moved this request back to `queued` between the worker's slot claim and
/// its CAS: same attempt, still attributed to the account, and the newest history row is the admin's `dispatched -> queued`
/// with `pool_nonaktif` (the worker's own move writes actor `worker`, so a second worker cannot count it twice). The claim
/// took one off `antre` of the account for a request that is still waiting there (ADR-0014 D14 butir 5).
const SQL_DIPINDAH_ADMIN: &str = "SELECT EXISTS (SELECT 1 FROM request r \
   WHERE r.request_id = $1 AND r.status = 'queued' AND r.attempt_count = $2 AND r.upstream_pool_id = $3 \
     AND (SELECT h.status_dari = 'dispatched' AND h.status_ke = 'queued' AND h.alasan = 'pool_nonaktif' \
                 AND h.aktor <> 'worker' AND h.objek_pemicu_id = $3 \
            FROM request_status_history h WHERE h.request_id = r.request_id ORDER BY h.seq DESC LIMIT 1))";

const SQL_HISTORY: &str = "INSERT INTO request_status_history \
    (request_id, seq, status_dari, status_ke, alasan, aktor, objek_pemicu_id) \
  SELECT $1, coalesce(max(h.seq), 0) + 1, $2::text, $3::text, $4::text, 'worker', $5::uuid \
    FROM request_status_history h WHERE h.request_id = $1";

const SQL_LOG: &str = "INSERT INTO transaction_log \
    (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id, \
     downstream_endpoint_id, provider_config_version, endpoint_config_version, nik, \
     requested_at, log_mode, request_payload, worker_id, downstream_pool_id) \
  VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)";

const SQL_GERBANG_CANCEL: &str = concat!(
    "WITH e AS (SELECT n.entitas_id, n.cancel_reason FROM fn_entitas_nonaktif_pertama($1) n) \
     UPDATE request r \
        SET status = 'cancelled', cancel_reason = e.cancel_reason, cancelled_by = 'sistem', \
            completed_at = now(), webhook_status = ",
    status_webhook!(),
    " FROM e \
      WHERE r.request_id = $1 AND r.status = 'dispatched' AND r.attempt_count = 0 \
     RETURNING e.cancel_reason AS alasan, e.entitas_id AS objek"
);

const SQL_GERBANG_GAGAL: &str = concat!(
    "WITH e AS (SELECT n.entitas_id FROM fn_entitas_nonaktif_pertama($1) n) \
     UPDATE request r \
        SET status = 'failed', failure_reason = 'objek_nonaktif', completed_at = now(), \
            final_kode_transaksi = (SELECT t.kode_transaksi FROM transaction_log t \
                                     WHERE t.request_id = $1 ORDER BY t.attempt_no DESC LIMIT 1), \
            webhook_status = ",
    status_webhook!(),
    " FROM e \
      WHERE r.request_id = $1 AND r.status = 'dispatched' AND r.attempt_count > 0 \
     RETURNING 'objek_nonaktif'::text AS alasan, e.entitas_id AS objek"
);

const SQL_LENGKAPI_LOG: &str = "UPDATE transaction_log \
    SET responded_at = $2, duration_ms = $3, status_akses = $4, provider_http_status = $5, \
        error_class = $6, response_payload = $7, response_hash = $8, provider_response_code = $9 \
  WHERE kode_transaksi = $1 AND status_akses IS NULL";

const SQL_DONE: &str = concat!(
    "UPDATE request r \
        SET status = 'done', completed_at = now(), final_kode_transaksi = $3, \
            output_payload = $4, sumber_hasil = 'provider', webhook_status = ",
    status_webhook!(),
    " WHERE r.request_id = $1 AND r.status = 'in_flight' AND r.attempt_count = $2"
);

const SQL_GAGAL: &str = concat!(
    "UPDATE request r \
        SET status = 'failed', completed_at = now(), final_kode_transaksi = $3, \
            failure_reason = $4, output_payload = $5, webhook_status = ",
    status_webhook!(),
    " WHERE r.request_id = $1 AND r.status = 'in_flight' AND r.attempt_count = $2"
);

/// Retry kembali `queued` (async saja, §3 dan §5); predikat `mode` di kueri.
const SQL_ANTRE: &str = "UPDATE request r SET status = 'queued', not_before = $3 \
  WHERE r.request_id = $1 AND r.status = 'in_flight' AND r.attempt_count = $2 \
    AND r.mode = 'async'";

fn galat_pg(e: sqlx::Error) -> QueueError {
    QueueError::Handler(format!("postgres: {e}"))
}

fn konfigurasi(pesan: impl Into<String>) -> QueueError {
    QueueError::Handler(pesan.into())
}

fn kol<'r, T>(baris: &'r PgRow, nama: &str) -> Result<T, QueueError>
where
    T: sqlx::Decode<'r, Postgres> + sqlx::Type<Postgres>,
{
    baris
        .try_get(nama)
        .map_err(|e| QueueError::Handler(format!("kolom {nama}: {e}")))
}

async fn tulis_history(
    tx: &mut Transaction<'_, Postgres>,
    request_id: Uuid,
    dari: &str,
    ke: &str,
    alasan: Option<String>,
    objek: Option<Uuid>,
) -> Result<(), QueueError> {
    sqlx::query(SQL_HISTORY)
        .bind(request_id)
        .bind(dari)
        .bind(ke)
        .bind(alasan)
        .bind(objek)
        .execute(&mut **tx)
        .await
        .map_err(galat_pg)?;
    Ok(())
}

/// NIK untuk `transaction_log.nik`: field input `NIK` bila 16 digit.
fn nik_dari(input: &BTreeMap<String, String>) -> Option<String> {
    input
        .get("NIK")
        .filter(|n| n.len() == 16 && n.bytes().all(|c| c.is_ascii_digit()))
        .cloned()
}

/// Handler pesan worker. Semua dependensi masuk lewat konstruktor sehingga uji
/// memakai PostgreSQL (`pr_worker`), Redis, dan mock provider sungguhan.
pub struct Handler<P, K> {
    pool: PgPool,
    kuota: K,
    pemanggil: P,
    brankas: Brankas,
    acak: Box<dyn SumberAcakBackoff>,
    worker_id: String,
    /// Settings of the account health recorder, read from `konfigurasi_platform` at most every 30 s (ADR-0014 D3).
    sehat: CacheKonfigurasiSehat,
}

impl<P, K> Handler<P, K>
where
    P: PemanggilProvider,
    K: KuotaStore,
{
    pub fn baru(
        pool: PgPool,
        kuota: K,
        pemanggil: P,
        brankas: Brankas,
        acak: Box<dyn SumberAcakBackoff>,
        worker_id: impl Into<String>,
    ) -> Self {
        Self {
            pool,
            kuota,
            pemanggil,
            brankas,
            acak,
            worker_id: worker_id.into(),
            sehat: CacheKonfigurasiSehat::baru(),
        }
    }

    /// Proses satu `request_id`. Lihat dokumentasi modul untuk urutannya.
    pub async fn proses(&self, request_id: Uuid) -> Result<Hasil, QueueError> {
        let Some(b) = sqlx::query(SQL_BACA)
            .bind(request_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(galat_pg)?
        else {
            return Ok(Hasil::BukanDispatched);
        };
        let status: String = kol(&b, "status")?;
        if status != "dispatched" {
            return Ok(Hasil::BukanDispatched);
        }
        let mode: String = kol(&b, "mode")?;
        if mode != "async" {
            return Err(konfigurasi("request sync tidak pernah masuk antrean"));
        }

        let attempt_count: i32 = kol(&b, "attempt_count")?;
        let pool_id: Uuid = kol(&b, "upstream_pool_id")?;
        let pool = pool_id.to_string();
        let rid = request_id.to_string();
        // Nomor slot = attempt_count sesudah CAS (`PermintaanToken::nomor_percobaan`).
        let nomor = i64::from(attempt_count) + 1;
        let parameter: Json<Value> = kol(&b, "parameter_dispatch")?;
        let timeout_detik = parameter
            .0
            .get("timeout_total_upstream_detik")
            .and_then(Value::as_i64)
            .filter(|d| *d > 0)
            .unwrap_or(TIMEOUT_UPSTREAM_BAWAAN_DETIK);
        let ttl_slot_mikro = (timeout_detik + TTL_SLOT_TAMBAHAN_DETIK) * 1_000_000;

        // Langkah 2: konfigurasi, secret, render. Semua yang bisa gagal terjadi di
        // sini, sebelum efek samping apa pun di Redis atau PostgreSQL.
        let dokumen: Option<Json<Value>> = kol(&b, "dokumen_provider")?;
        let dokumen =
            dokumen.ok_or_else(|| konfigurasi("provider tanpa versi konfigurasi aktif"))?;
        let dok =
            render::baca_dokumen_provider(&dokumen.0).map_err(|e| konfigurasi(e.to_string()))?;
        // Mode wajib cocok dengan bahannya (ARC-239). Ditolak sebelum CAS supaya
        // tidak ada baris log dan kuota untuk panggilan yang tidak pernah keluar
        // (M-03), sama dengan `siapkan` di jalur sync.
        let trust = dok.trust().map_err(|e| konfigurasi(e.to_string()))?;
        self.pemanggil
            .siapkan_trust(&trust)
            .map_err(|e| konfigurasi(format!("klien TLS provider: {e}")))?;
        let dok_endpoint: Option<Json<Value>> = kol(&b, "dokumen_endpoint")?;
        let literal = render::parameter_literal(dok_endpoint.as_ref().map(|j| &j.0));
        let input_payload: Option<Json<Value>> = kol(&b, "input_payload")?;
        let input = render::nilai_input(input_payload.as_ref().map(|j| &j.0));
        let nama = render::nama_secret(&[dok.base_url.as_str(), dok.body_template.as_str()]);
        let secret = self.buka_secret(pool_id, &nama).await?;

        let kode = Uuid::now_v7();
        let rakitan = render::rakit(&dok, &input, &literal, &secret, kode)
            .map_err(|e| konfigurasi(format!("render template: {e}")))?;
        // Allowlist egress seperti `siapkan` di jalur sync (R-04): nilai secret di
        // URL (mis. userinfo) bisa menggeser host hasil render. Ditolak sebelum
        // CAS, slot, dan log; pesan galat tidak memuat URL maupun nilai.
        let allowlist = Allowlist::dari_base_url(&dok.base_url)
            .map_err(|_| konfigurasi("base_url provider bukan URL http(s) yang sah"))?;
        let url_kabel = reqwest::Url::parse(&rakitan.kabel_url)
            .map_err(|_| konfigurasi("URL hasil render bukan URL yang sah"))?;
        if !allowlist.izinkan(&url_kabel) {
            return Err(konfigurasi("URL hasil render di luar allowlist provider"));
        }

        let log_mode_provider: Option<String> = kol(&b, "log_mode_provider")?;
        let log_mode_endpoint: Option<String> = kol(&b, "log_mode_endpoint")?;
        // Endpoint hanya boleh lebih ketat dari provider (ADR-0001 bagian 7).
        let full = log_mode_provider.as_deref() == Some("full_payload")
            && log_mode_endpoint.as_deref() != Some("metadata_only");
        let log_mode = if full {
            "full_payload"
        } else {
            "metadata_only"
        };
        let request_payload = full.then(|| Json(render::payload_permintaan(&dok.metode, &rakitan)));

        // Another active route besides this account: an account-level refusal is then not final (ADR-0014 D8 butir 4).
        let ada_rute_lain: bool = kol(&b, "ada_rute_lain")?;
        let ttl: Option<DateTime<Utc>> = kol(&b, "ttl_expires_at")?;
        let ttl = ttl.ok_or_else(|| konfigurasi("request async tanpa ttl_expires_at"))?;
        let kebijakan = KebijakanBackoff {
            base_detik: u32::try_from(kol::<i32>(&b, "retry_backoff_base_detik")?).unwrap_or(5),
            cap_detik: u32::try_from(kol::<i32>(&b, "retry_backoff_cap_detik")?).unwrap_or(300),
            batas_percobaan: u32::try_from(kol::<i32>(&b, "batas_percobaan")?).unwrap_or(1),
        };
        let provider_versi: Option<i32> = kol(&b, "provider_versi")?;
        let provider_versi =
            provider_versi.ok_or_else(|| konfigurasi("provider tanpa versi konfigurasi aktif"))?;
        let endpoint_versi: i32 = kol(&b, "endpoint_versi")?;

        // `requested_at` dibuat di Rust dan dipakai untuk log, periode, dan
        // ember sekaligus (§5a.1 butir 1d).
        let requested_at = Utc::now();
        let periode = periode_dari_baris(&b, requested_at)
            .map_err(|e| konfigurasi(format!("periode kuota: {e}")))?;
        let jendela: String = kol(&b, "jendela_kuota")?;
        let ctx = KonteksKuota {
            pool_id: pool.clone(),
            periode_mulai: periode.mulai,
            requested_at,
            mode: if jendela == "kalender" {
                ModeJendela::Kalender
            } else {
                ModeJendela::Bergulir
            },
            kuota_efektif: kol(&b, "kuota_efektif")?,
        };

        // Langkah 3: klaim slot (D1.5), efek samping pertama. Semua langkah yang
        // bisa gagal sudah lewat, sehingga pesan yang ditolak (`Err`) tidak pernah
        // mengurangi `antre`. `dari_antre = 1`: nilai 0 hanya untuk rekonsiliasi.
        let klaim = tokio::time::timeout(
            BATAS_REDIS,
            self.kuota
                .klaim_slot(&pool, &rid, nomor, ttl_slot_mikro, true),
        )
        .await;
        match klaim {
            Ok(Ok(HasilKlaim::Diperpanjang { .. })) => {}
            Ok(Ok(lain)) => {
                tracing::warn!(request_id = %request_id, hasil = ?lain,
                    "worker: slot percobaan tidak tersedia, ack tanpa panggilan");
                return Ok(Hasil::SlotTidakTersedia);
            }
            Ok(Err(e)) => {
                tracing::warn!(request_id = %request_id, error = %e,
                    "worker: klaim slot gagal, ack tanpa panggilan");
                return Ok(Hasil::SlotTidakTersedia);
            }
            Err(_) => {
                metrik::redis_failclosed(metrik::Komponen::Worker);
                tracing::warn!(request_id = %request_id,
                    "worker: klaim slot melewati 250 ms, ack tanpa panggilan");
                return Ok(Hasil::SlotTidakTersedia);
            }
        }

        // Langkah 4: CAS + history + log dalam satu transaksi.
        let mut tx = self.pool.begin().await.map_err(galat_pg)?;
        let menang = sqlx::query(SQL_CAS)
            .bind(request_id)
            .bind(attempt_count)
            .bind(requested_at)
            .bind(pool_id)
            .execute(&mut *tx)
            .await
            .map_err(galat_pg)?
            .rows_affected()
            == 1;
        if !menang {
            tx.rollback().await.map_err(galat_pg)?;
            return self
                .gerbang(request_id, attempt_count, pool_id, &pool, &rid, nomor)
                .await;
        }
        tulis_history(&mut tx, request_id, "dispatched", "in_flight", None, None).await?;
        sqlx::query(SQL_LOG)
            .bind(kode)
            .bind(request_id)
            .bind(attempt_count + 1)
            .bind(kol::<Uuid>(&b, "provider_id")?)
            .bind(pool_id)
            .bind(kol::<Uuid>(&b, "client_id")?)
            .bind(kol::<Uuid>(&b, "downstream_endpoint_id")?)
            .bind(provider_versi)
            .bind(endpoint_versi)
            .bind(nik_dari(&input))
            .bind(requested_at)
            .bind(log_mode)
            .bind(request_payload)
            .bind(self.worker_id.as_str())
            .bind(kol::<Option<Uuid>>(&b, "downstream_pool_id")?)
            .execute(&mut *tx)
            .await
            .map_err(galat_pg)?;
        tx.commit().await.map_err(galat_pg)?;

        // Langkah 5: INCR `attempts` sesudah log commit, sebelum panggilan.
        let tambah =
            tokio::time::timeout(BATAS_REDIS, self.kuota.tambah_attempts(&ctx, &rid, nomor)).await;
        match tambah {
            Ok(Ok(HasilTambah::Dicatat { .. })) => {}
            Ok(Ok(HasilTambah::DicatatTerlampaui {
                terpakai, kuota, ..
            })) => {
                // Jaring pengaman M-02: percobaan tetap terjadi dan tercatat.
                tracing::error!(request_id = %request_id, upstream_pool_id = %pool,
                    terpakai, kuota, "worker: terpakai melewati kuota_efektif");
            }
            Ok(Ok(HasilTambah::SlotKedaluwarsa { .. })) => {
                metrik::slot_kedaluwarsa(&pool, 1);
                tracing::warn!(request_id = %request_id, kode_transaksi = %kode,
                    "worker: slot kedaluwarsa sebelum panggilan, log untuk reconciler");
                return Ok(Hasil::TanpaPanggilan);
            }
            Ok(Err(e)) => {
                tracing::warn!(request_id = %request_id, kode_transaksi = %kode, error = %e,
                    "worker: INCR attempts gagal, upstream tidak dipanggil");
                return Ok(Hasil::TanpaPanggilan);
            }
            Err(_) => {
                metrik::redis_failclosed(metrik::Komponen::Worker);
                tracing::warn!(request_id = %request_id, kode_transaksi = %kode,
                    "worker: INCR attempts melewati 250 ms, upstream tidak dipanggil");
                return Ok(Hasil::TanpaPanggilan);
            }
        }

        // Langkah 6: panggilan upstream. Secret hanya di memori.
        let kabel = PermintaanKabel {
            metode: dok.metode.clone(),
            url: rakitan.kabel_url.clone(),
            body: rakitan.kabel_body.clone(),
            trust,
            batas_total: Duration::from_secs(u64::try_from(timeout_detik).unwrap_or(20)),
        };
        let mulai = Instant::now();
        let hasil = self.pemanggil.panggil(&kabel).await;
        let durasi = i32::try_from(mulai.elapsed().as_millis()).unwrap_or(i32::MAX);
        let sekarang = Utc::now();

        let akhir = keputusan::nilai_hasil(&hasil, &secret);
        // Satu kenaikan per panggilan yang kembali, sebelum penulisan database:
        // hasil terlambat yang dibuang di bawah tetap percobaan yang dilihat provider.
        upstream_attempt(
            pool_id,
            StatusAkses::dari_str(akhir.status_akses),
            akhir.error_class,
        );
        // Same rule for the account's health (ADR-0014 D3 butir 7, 8): every call that returned is an input, also the
        // late one dropped below. The member is the slot member this attempt holds, so a half-open probe closes itself.
        self.catat_sehat(pool_id, &member_slot(&rid, nomor), &akhir)
            .await;
        let status = keputusan::status_final(
            &akhir,
            &kebijakan,
            u32::try_from(nomor).unwrap_or(u32::MAX),
            sekarang,
            ttl,
            self.acak.as_ref(),
            ada_rute_lain,
        );
        let response_payload = if full {
            hasil
                .as_ref()
                .ok()
                .map(|r| Json(render::payload_respons(&r.body, &secret)))
        } else {
            None
        };

        // SHA-256 byte body mentah (sebelum parse dan penyamaran secret); NULL
        // tanpa respons HTTP (transport gagal), juga untuk `chk_tls`.
        let response_hash = hasil.as_ref().ok().map(|r| r.sha256_hex());

        // Langkah 7: lengkapi log + status dalam satu transaksi.
        let mut tx = self.pool.begin().await.map_err(galat_pg)?;
        let log = sqlx::query(SQL_LENGKAPI_LOG)
            .bind(kode)
            .bind(akhir.ada_respons.then_some(sekarang))
            .bind(durasi)
            .bind(akhir.status_akses)
            .bind(akhir.http_status.map(i32::from))
            .bind(akhir.error_class.map(|k| k.as_str()))
            .bind(response_payload)
            .bind(response_hash)
            .bind(Option::<&str>::None)
            .execute(&mut *tx)
            .await
            .map_err(galat_pg)?
            .rows_affected();
        if log != 1 {
            tx.rollback().await.map_err(galat_pg)?;
            tracing::warn!(request_id = %request_id, kode_transaksi = %kode,
                "worker: log sudah ditutup reconciler, hasil terlambat dibuang");
            return Ok(Hasil::HasilTerlambat);
        }
        let n = attempt_count + 1;
        let (diubah, ke, alasan, hasil_akhir) = match &status {
            StatusFinal::Done(output) => {
                let d = sqlx::query(SQL_DONE)
                    .bind(request_id)
                    .bind(n)
                    .bind(kode)
                    .bind(Json(output.clone()))
                    .execute(&mut *tx)
                    .await
                    .map_err(galat_pg)?
                    .rows_affected();
                (d, "done", None, Hasil::Done)
            }
            StatusFinal::Gagal(reason, output) => {
                let d = sqlx::query(SQL_GAGAL)
                    .bind(request_id)
                    .bind(n)
                    .bind(kode)
                    .bind(*reason)
                    .bind(output.as_ref().map(|v| Json(v.clone())))
                    .execute(&mut *tx)
                    .await
                    .map_err(galat_pg)?
                    .rows_affected();
                (
                    d,
                    "failed",
                    Some((*reason).to_owned()),
                    Hasil::Gagal(reason),
                )
            }
            StatusFinal::Antre(not_before) => {
                let d = sqlx::query(SQL_ANTRE)
                    .bind(request_id)
                    .bind(n)
                    .bind(*not_before)
                    .execute(&mut *tx)
                    .await
                    .map_err(galat_pg)?
                    .rows_affected();
                let alasan = akhir.error_class.map(|k| k.as_str().to_owned());
                (d, "queued", alasan, Hasil::Retry(*not_before))
            }
        };
        if diubah != 1 {
            tx.rollback().await.map_err(galat_pg)?;
            tracing::warn!(request_id = %request_id, kode_transaksi = %kode,
                "worker: request bukan lagi in_flight, hasil terlambat dibuang");
            return Ok(Hasil::HasilTerlambat);
        }
        tulis_history(&mut tx, request_id, "in_flight", ke, alasan, None).await?;
        tx.commit().await.map_err(galat_pg)?;

        // Langkah 8: retry mengembalikan request ke antrean, lalu lepas slot, lalu ack.
        if matches!(hasil_akhir, Hasil::Retry(_)) {
            self.antre_naik(&pool, &rid).await;
        }
        self.lepas(&pool, &rid, nomor).await;
        tracing::info!(request_id = %request_id, kode_transaksi = %kode,
            status_akses = akhir.status_akses, status = ke, "worker: percobaan selesai");
        Ok(hasil_akhir)
    }

    /// CAS nol baris (§3a.4 butir 1): bila status masih `dispatched` dan ada
    /// entitas nonaktif, jalankan transisi K-20 sebagai compare-and-set dari
    /// `dispatched`. Selain itu pihak lain menang: ack tanpa efek samping.
    async fn gerbang(
        &self,
        request_id: Uuid,
        attempt_count: i32,
        pool_id: Uuid,
        pool: &str,
        rid: &str,
        nomor: i64,
    ) -> Result<Hasil, QueueError> {
        let (sql, ke) = if attempt_count == 0 {
            (SQL_GERBANG_CANCEL, "cancelled")
        } else {
            (SQL_GERBANG_GAGAL, "failed")
        };
        let mut tx = self.pool.begin().await.map_err(galat_pg)?;
        let baris = sqlx::query(sql)
            .bind(request_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(galat_pg)?;
        let Some(baris) = baris else {
            tx.rollback().await.map_err(galat_pg)?;
            return self
                .pindah(request_id, attempt_count, pool_id, pool, rid, nomor)
                .await;
        };
        let alasan: String = kol(&baris, "alasan")?;
        let objek: Uuid = kol(&baris, "objek")?;
        tulis_history(
            &mut tx,
            request_id,
            "dispatched",
            ke,
            Some(alasan.clone()),
            Some(objek),
        )
        .await?;
        if ke == "cancelled" {
            // P-02 di transaksi transisi terminal (§3, §7.2).
            sqlx::query("SELECT fn_purge_p02($1)")
                .bind(request_id)
                .execute(&mut *tx)
                .await
                .map_err(galat_pg)?;
        }
        tx.commit().await.map_err(galat_pg)?;
        // Slot dilepas saat ack (§3a.4): percobaan ini tidak pernah terjadi.
        self.lepas(pool, rid, nomor).await;
        tracing::info!(request_id = %request_id, status = ke, alasan = %alasan,
            "worker: gerbang dispatch menutup request");
        Ok(Hasil::Gerbang { status: ke, alasan })
    }

    /// Records what the returned call means for the account's health (ADR-0014 D3). Best-effort: the Redis command has
    /// 250 ms, and a failure only means the account learns nothing from this call. The line carries the account id and
    /// the error text of the store, never a URL or a secret.
    async fn catat_sehat(&self, pool_id: Uuid, member: &str, akhir: &Akhir) {
        let hasil = kelas_sehat(akhir.error_class, akhir.retry_after);
        let konf = self.sehat.baca(&self.pool).await;
        let pool = pool_id.to_string();
        match tokio::time::timeout(
            BATAS_REDIS,
            self.kuota
                .catat_sehat(&pool, member, &hasil, &konf, jitter_permil()),
        )
        .await
        {
            Ok(Ok(Some(t))) => akun_transisi(pool_id, &t),
            Ok(Ok(None)) => {}
            Ok(Err(e)) => {
                tracing::warn!(upstream_pool_id = %pool_id, error = %e, "worker: pencatatan kesehatan akun gagal");
            }
            Err(_) => {
                tracing::warn!(upstream_pool_id = %pool_id, "worker: pencatatan kesehatan akun melewati 250 ms");
            }
        }
    }

    /// No entity closes the request, but the CAS failed: if the account was deactivated and another active route exists, the
    /// request moves back to `queued` (ADR-0014 D14 butir 3). The slot claim at step 3 already took one off `antre` of the
    /// account, while the request stays attributed to it until the next dispatch, so `antre` goes up again and the slot is
    /// released. If the mass action got there first (the request is already `queued` on the account by the admin's
    /// transition), the claim still took one off `antre` for a request that waits there, so `antre` goes up again and the
    /// slot is released too. Anything else means another writer won: ack without effects. One window stays: when the
    /// dispatcher has already sent the request to another account (B1), the claim and the dispatcher's own correction have
    /// both lowered `antre` of the old account, and only the next rebuild repairs it (ADR-0014 section 7).
    async fn pindah(
        &self,
        request_id: Uuid,
        attempt_count: i32,
        pool_id: Uuid,
        pool: &str,
        rid: &str,
        nomor: i64,
    ) -> Result<Hasil, QueueError> {
        let mut tx = self.pool.begin().await.map_err(galat_pg)?;
        let baris = sqlx::query(SQL_GERBANG_PINDAH)
            .bind(request_id)
            .bind(attempt_count)
            .bind(pool_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(galat_pg)?;
        let Some(baris) = baris else {
            tx.rollback().await.map_err(galat_pg)?;
            let sudah_dipindah: bool = sqlx::query_scalar(SQL_DIPINDAH_ADMIN)
                .bind(request_id)
                .bind(attempt_count)
                .bind(pool_id)
                .fetch_one(&self.pool)
                .await
                .map_err(galat_pg)?;
            if sudah_dipindah {
                self.antre_naik(pool, rid).await;
                self.lepas(pool, rid, nomor).await;
                tracing::info!(request_id = %request_id, upstream_pool_id = %pool_id,
                    "worker: request sudah dipindah K-20, klaim dikembalikan");
            }
            return Ok(Hasil::KalahCas);
        };
        let akun: Uuid = kol(&baris, "objek")?;
        tulis_history(
            &mut tx,
            request_id,
            "dispatched",
            "queued",
            Some("pool_nonaktif".to_owned()),
            Some(akun),
        )
        .await?;
        tx.commit().await.map_err(galat_pg)?;
        self.antre_naik(pool, rid).await;
        self.lepas(pool, rid, nomor).await;
        tracing::info!(request_id = %request_id, upstream_pool_id = %akun,
            "worker: akun dinonaktifkan, request kembali ke antrean");
        Ok(Hasil::Dipindah)
    }

    /// Buka secret yang dirujuk template untuk akun (upstream pool) request ini: override akun
    /// dulu, lalu global (ADR-0014 D2). Nama yang tidak ada atau gagal dibuka menolak pesan
    /// sebelum commit (tanpa panggilan). Pesan galat menyebut nama dan akun, tidak pernah nilai.
    async fn buka_secret(
        &self,
        upstream_pool_id: Uuid,
        nama: &[String],
    ) -> Result<BTreeMap<String, String>, QueueError> {
        buka_secret_akun(&self.pool, &self.brankas, upstream_pool_id, nama)
            .await
            .map_err(|e| konfigurasi(e.to_string()))
    }

    /// Sesudah commit retry: klaim slot (langkah 3) sudah mengurangi `antre`,
    /// padahal request kembali `queued`, jadi `antre` naik satu (AC-25, CW3;
    /// pasangan koreksi `+1` reconciler). Best-effort: Redis gagal atau lambat
    /// tidak membatalkan ack, karena rebuild menghitung ulang `antre` dari
    /// PostgreSQL.
    async fn antre_naik(&self, pool: &str, rid: &str) {
        match tokio::time::timeout(BATAS_REDIS, self.kuota.ubah_antre(pool, 1)).await {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => {
                tracing::warn!(request_id = %rid, error = %e, "worker: koreksi antre gagal");
            }
            Err(_) => {
                tracing::warn!(request_id = %rid, "worker: koreksi antre melewati 250 ms");
            }
        }
    }

    async fn lepas(&self, pool: &str, rid: &str, nomor: i64) {
        let hasil = tokio::time::timeout(
            BATAS_REDIS,
            self.kuota.lepas_slot(pool, rid, nomor, AsalLepas::Kas),
        )
        .await;
        match hasil {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => {
                tracing::warn!(request_id = %rid, error = %e, "worker: lepas slot gagal");
            }
            Err(_) => {
                tracing::warn!(request_id = %rid, "worker: lepas slot melewati 250 ms");
            }
        }
    }
}
