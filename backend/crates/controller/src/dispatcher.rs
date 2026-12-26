//! Dispatcher controller (ARC-70, R2 T3 spec `f0-controller-worker`,
//! ADR-0001 §4, §5, §5a.1, §5a.3; ADR-0014 D7).
//!
//! Satu putaran memilih request, bukan upstream pool:
//!
//! 1. Dalam satu transaksi pendek, pilih satu request `queued` async terbaik
//!    `(prioritas_efektif, dispatch_key)` di seluruh downstream pool yang punya
//!    rute aktif dan belum terblokir di putaran ini, dengan `FOR UPDATE SKIP
//!    LOCKED` (AC-7). `dispatch_key` acak CSPRNG dari intake, jadi daftar NIK
//!    berurutan tidak dikirim berurutan (K-05). Request menunggu retry diambil
//!    bersama request baru: retry tidak dipaku ke akun percobaan sebelumnya.
//! 2. Pilih akun lewat pemilih rute (`core::rute`, anti-afinitas untuk retry) dan minta token berurutan:
//!    `kuota_ambil_token_rute.lua` bila downstream pool punya dua rute aktif atau lebih, selain itu
//!    `kuota_ambil_token.lua` persis seperti sebelum F2 (R-1; `sync = false`, AC-8). Token pertama yang diberikan
//!    menang; penolakan seluas akun memblokir akun itu untuk sisa putaran, dan downstream pool yang semua akunnya
//!    terblokir ikut terblokir.
//! 3. Compare-and-set `queued → dispatched` (mengisi `upstream_pool_id`) plus
//!    baris history, commit, pindahkan booking `antre` bila akun dispatch bukan
//!    akun yang memegangnya, **baru** publish `request_id` (AC-9). Publish yang
//!    gagal tidak membatalkan status: reconciler mengembalikan request
//!    `dispatched` yang macet ke `queued` (AC-22).
//! 4. Tidur jeda acak di dalam satu slot token akun itu, 0 sampai `1/rate` (AC-10).
//!
//! Satu putaran dibatasi jumlah dan waktu ([`KonfigurasiPutaran`]) supaya
//! pemanggil bisa memeriksa leader lock di antara putaran.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use chrono::{DateTime, Utc};
use poolrouter_core::kuota::pemulihan::GalatPemulihan;
use poolrouter_core::kuota::store::{
    AsalLepas, GalatStore, HasilToken, KonteksKuota, KuotaStore, ModeJendela, PermintaanToken,
};
use poolrouter_core::kuota::sumber_pg::{ParameterDispatch, periode_dari_baris, sql_pool_antre};
use poolrouter_core::queue::{JobPublisher, nama_antrean_upstream};
use poolrouter_core::rute::metrik::{PeranRute, rute_pilih};
use poolrouter_core::rute::{
    AcakRuteAwsLc, KursorRute, RuteAkun, StrategiRute, SumberAcakRute, urutkan_rute,
};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::transisi::catat_history;

/// Sumber jeda acak K-05. Produksi memakai [`JedaAwsLc`]; uji memakai
/// [`JedaTetap`] supaya waktu putaran bisa diperkirakan.
pub trait SumberJeda: Send + Sync {
    /// Nilai di `min_mikro..=maks_mikro` (`min_mikro` sudah di `0..=maks_mikro`).
    fn jeda_mikro(&self, min_mikro: i64, maks_mikro: i64) -> i64;
}

/// Jeda acak seragam dari `aws-lc-rs` (ADR-0004 §4.4).
#[derive(Default)]
pub struct JedaAwsLc(SystemRandom);

impl JedaAwsLc {
    pub fn baru() -> Self {
        Self(SystemRandom::new())
    }
}

impl SumberJeda for JedaAwsLc {
    fn jeda_mikro(&self, min_mikro: i64, maks_mikro: i64) -> i64 {
        if maks_mikro <= 0 {
            return 0;
        }
        let min_mikro = min_mikro.clamp(0, maks_mikro);
        let mut buf = [0u8; 8];
        // RNG sistem gagal: tanpa jeda. Jeda hanya pengacak waktu; rate tetap
        // dijaga skrip token, jadi ini tidak pernah menambah panggilan.
        if self.0.fill(&mut buf).is_err() {
            return 0;
        }
        let v = u64::from_le_bytes(buf);
        // Bias modulo diabaikan: rentang <= 1e6 jauh di bawah 2^64.
        min_mikro + (v % ((maks_mikro - min_mikro) as u64 + 1)) as i64
    }
}

/// Jeda tetap untuk uji, dipotong ke rentang `min..=maks`.
pub struct JedaTetap(pub i64);

impl SumberJeda for JedaTetap {
    fn jeda_mikro(&self, min_mikro: i64, maks_mikro: i64) -> i64 {
        let maks = maks_mikro.max(0);
        self.0.clamp(min_mikro.clamp(0, maks), maks)
    }
}

/// Batas satu putaran.
#[derive(Debug, Clone)]
pub struct KonfigurasiPutaran {
    /// Paling banyak request yang di-dispatch lewat satu upstream pool per putaran.
    pub batas_per_pool: usize,
    /// Batas waktu dinding satu putaran.
    pub batas_waktu: Duration,
    /// Hanya akun (upstream pool) ini, dan hanya request yang belum dipaku atau dipaku ke salah satunya (uji dan operasi
    /// terarah). `None` = semua akun aktif.
    pub saring_pool: Option<Vec<Uuid>>,
}

impl Default for KonfigurasiPutaran {
    fn default() -> Self {
        Self {
            batas_per_pool: 500,
            batas_waktu: Duration::from_secs(2),
            saring_pool: None,
        }
    }
}

/// Hasil satu putaran, untuk log dan uji.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RingkasanPutaran {
    /// Request yang berpindah ke `dispatched`, urut waktu.
    pub dikirim: Vec<Uuid>,
    /// Publish yang gagal sesudah commit (dipulihkan reconciler).
    pub publish_gagal: usize,
    /// Request menunggu retry yang dilewati karena retry budget habis.
    pub dilewati_retry: usize,
    /// Redis tidak tersedia atau belum siap: putaran berhenti (fail-closed).
    pub redis_tidak_siap: bool,
    /// Tunggu terpendek yang dilaporkan skrip token (rate), mikrodetik.
    pub tunggu_mikro: Option<i64>,
}

/// Apa yang dilakukan dispatcher dengan jawaban skrip token satu akun.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeputusanToken {
    /// Token diberikan: transisi lalu publish.
    Kirim,
    /// Retry budget habis untuk request menunggu retry: akun ini tidak bisa memberi request ini token. Bila tidak ada
    /// akun lain yang memberi, request ini saja dilewati dan request lain tetap jalan (§5a.3, AC-8).
    Lewati,
    /// Penolakan seluas akun (rate, kuota, porsi sync, konkurensi, slot ganda, anggaran, akun istirahat): akun ini
    /// diblokir untuk sisa putaran. Downstream pool yang semua akunnya terblokir ikut terblokir.
    BlokirAkun,
}

/// Keputusan murni atas jawaban token; `attempt_count` dibaca dari baris.
pub fn putuskan_token(hasil: &HasilToken, attempt_count: i32) -> KeputusanToken {
    match hasil {
        HasilToken::Diberikan(_) => KeputusanToken::Kirim,
        HasilToken::RetryBudgetHabis(_) if attempt_count > 0 => KeputusanToken::Lewati,
        _ => KeputusanToken::BlokirAkun,
    }
}

/// Sumber acak dan kursor pemilih rute untuk satu dispatcher (ADR-0014 D5). Kursor `round_robin` hidup selama dispatcher
/// berjalan; leader baru mulai dari nol.
pub struct PemilihDispatch<'a> {
    pub acak: &'a dyn SumberAcakRute,
    pub kursor: &'a KursorRute,
}

/// `floor(kuota_harian * (1 - margin))` dengan margin tiga desimal
/// (`numeric(4,3)`), dihitung dalam bilangan bulat supaya tidak ada galat
/// pembulatan float di batas kuota (M-02).
pub fn kuota_efektif(kuota_harian: i64, margin_teks: &str) -> Option<i64> {
    let margin: f64 = margin_teks.trim().parse().ok()?;
    if !(0.0..1.0).contains(&margin) {
        return None;
    }
    let margin_mili = (margin * 1000.0).round() as i64;
    let hasil = kuota_harian.checked_mul(1000 - margin_mili)? / 1000;
    (hasil > 0).then_some(hasil)
}

/// Konfigurasi satu upstream pool, dibaca ulang setiap putaran.
struct PoolDispatch {
    id: Uuid,
    konteks: KonteksKuota,
    parameter: ParameterDispatch,
    rasio_retry: f64,
    retry_min: i64,
    porsi_sync: f64,
}

const SQL_POOL: &str = "SELECT upstream_pool_id, kuota_harian, margin_kuota::text AS margin_kuota,
        jendela_kuota, parameter_dispatch, porsi_sync_maks::text AS porsi_sync_maks,
        retry_rasio::text AS retry_rasio, retry_min_per_jam,
        reset_kuota_jam, reset_kuota_zona, reset_kuota_berlaku_mulai,
        reset_kuota_jam_berikut, reset_kuota_zona_berikut
   FROM upstream_pool
  WHERE aktif
  ORDER BY upstream_pool_id";

fn pool_dari_baris(baris: &PgRow, sekarang: DateTime<Utc>) -> Result<PoolDispatch, String> {
    let ambil = |e: sqlx::Error| e.to_string();
    let id: Uuid = baris.try_get("upstream_pool_id").map_err(ambil)?;
    let kuota_harian: i32 = baris.try_get("kuota_harian").map_err(ambil)?;
    let margin: String = baris.try_get("margin_kuota").map_err(ambil)?;
    let jendela: String = baris.try_get("jendela_kuota").map_err(ambil)?;
    let parameter: sqlx::types::Json<serde_json::Value> =
        baris.try_get("parameter_dispatch").map_err(ambil)?;
    let angka = |kolom: &str| -> Result<f64, String> {
        baris
            .try_get::<String, _>(kolom)
            .map_err(|e| e.to_string())?
            .parse::<f64>()
            .map_err(|e| format!("{kolom}: {e}"))
    };
    let retry_min: i32 = baris.try_get("retry_min_per_jam").map_err(ambil)?;
    let periode = periode_dari_baris(baris, sekarang).map_err(|e: GalatPemulihan| e.to_string())?;
    let kuota_efektif = kuota_efektif(i64::from(kuota_harian), &margin)
        .ok_or_else(|| format!("kuota efektif pool {id} tidak sah"))?;
    Ok(PoolDispatch {
        id,
        konteks: KonteksKuota {
            pool_id: id.to_string(),
            periode_mulai: periode.mulai,
            requested_at: sekarang,
            mode: if jendela == "kalender" {
                ModeJendela::Kalender
            } else {
                ModeJendela::Bergulir
            },
            kuota_efektif,
        },
        parameter: ParameterDispatch::dari_json(&parameter.0).map_err(|e| e.to_string())?,
        rasio_retry: angka("retry_rasio")?,
        retry_min: i64::from(retry_min),
        porsi_sync: angka("porsi_sync_maks")?,
    })
}

/// Berapa kandidat teratas yang dibaca dari tiap sumber (satu downstream pool,
/// request baru dan request menunggu retry bersama) sebelum dikunci. Harus lebih besar dari jumlah
/// dispatcher yang boleh memegang kunci baris bersamaan: `SKIP LOCKED` hanya
/// melewati baris yang sudah dikunci dispatcher lain, jadi kandidat yang
/// dikunci semua tidak menyisakan pilihan di putaran itu. Hanya satu leader
/// yang berjalan di produksi; uji AC-11 memakai dua.
const KANDIDAT_PER_SUMBER: i64 = 32;

/// Rute aktif (`r.aktif` dan `u.aktif`) semua downstream pool dengan strateginya, dibaca ulang setiap putaran.
const SQL_RUTE_AKTIF: &str =
    "SELECT rt.downstream_pool_id, rt.upstream_pool_id, rt.prioritas_rute, rt.bobot,
        d.strategi_rute
   FROM downstream_pool_rute rt
   JOIN upstream_pool u ON u.upstream_pool_id = rt.upstream_pool_id
   JOIN downstream_pool d ON d.downstream_pool_id = rt.downstream_pool_id
  WHERE rt.aktif AND u.aktif
  ORDER BY rt.downstream_pool_id, rt.upstream_pool_id";

/// Akun aktif satu downstream pool dan strategi pemilihnya.
struct RuteDownstream {
    strategi: StrategiRute,
    akun: Vec<RuteAkun>,
}

fn muat_rute(baris: &[PgRow]) -> HashMap<Uuid, RuteDownstream> {
    let mut peta: HashMap<Uuid, RuteDownstream> = HashMap::new();
    for b in baris {
        let baca = || -> Result<(Uuid, RuteAkun, String), sqlx::Error> {
            Ok((
                b.try_get("downstream_pool_id")?,
                RuteAkun {
                    upstream_pool_id: b.try_get("upstream_pool_id")?,
                    prioritas_rute: b.try_get("prioritas_rute")?,
                    bobot: b.try_get("bobot")?,
                },
                b.try_get("strategi_rute")?,
            ))
        };
        let Ok((dp, akun, strategi)) = baca() else {
            tracing::warn!("baris rute tidak terbaca; dilewati");
            continue;
        };
        let Some(strategi) = StrategiRute::dari_kolom(&strategi) else {
            tracing::warn!(downstream_pool_id = %dp, "strategi_rute tidak dikenal; downstream pool dilewati");
            continue;
        };
        peta.entry(dp)
            .or_insert_with(|| RuteDownstream {
                strategi,
                akun: Vec::new(),
            })
            .akun
            .push(akun);
    }
    peta
}

/// Kandidat berikutnya di seluruh downstream pool yang belum terblokir, urut `(prioritas_efektif, dispatch_key)`,
/// `FOR UPDATE SKIP LOCKED`. Request baru dan request menunggu retry diambil bersama dari downstream pool-nya
/// (ADR-0014 D7 butir 2): akun dipilih per request, jadi `upstream_pool_id` percobaan sebelumnya hanya dikembalikan
/// untuk anti-afinitas dan atribusi `antre`.
///
/// Bentuknya dipertahankan dari ARC-229 supaya `request_dispatch_idx` (`downstream_pool_id, prioritas_efektif,
/// dispatch_key`) terpakai berurutan, bukan seq scan plus sort seluruh antrean:
///
/// 1. `hulu`: downstream pool yang punya rute aktif dan belum terblokir, dihitung sekali per kueri dari tabel rute yang
///    kecil, bukan per baris `request`.
/// 2. `teratas`: per downstream pool, `KANDIDAT_PER_SUMBER` request teratas lewat indeks (`LATERAL ... LIMIT`). Tanpa
///    kunci: `FOR UPDATE` tidak boleh di `UNION` atau subquery ber-`LIMIT` yang menyebar kunci ke baris yang tidak
///    dipilih.
/// 3. Kueri luar mengunci kandidat terbaik yang tidak sedang dikunci dispatcher lain. Yang disortir paling banyak
///    `KANDIDAT_PER_SUMBER` kali jumlah downstream pool, berapa pun panjang antreannya.
///
/// Kolom hasil: `request_id`, `attempt_count`, `downstream_pool_id`, `upstream_pool_id` percobaan sebelumnya, dan
/// `pool_antre`, akun yang kini memegang `antre` request itu (fragmen [`sql_pool_antre`] yang sama dengan rebuild dan
/// penyapu), dibaca di bawah kunci baris sebelum compare-and-set mengisi `upstream_pool_id`.
///
/// Parameter: `$1` downstream pool yang terblokir, `$2` waktu sekarang, `$3` request yang dilewati putaran ini.
pub fn sql_calon_rute() -> String {
    format!(
        "WITH hulu AS (
            SELECT DISTINCT rt.downstream_pool_id
              FROM downstream_pool_rute rt
              JOIN upstream_pool u ON u.upstream_pool_id = rt.upstream_pool_id
             WHERE rt.aktif AND u.aktif
               AND rt.downstream_pool_id <> ALL($1)
         ), teratas AS (
            SELECT t.request_id
              FROM hulu h
             CROSS JOIN LATERAL (
                    SELECT q.request_id
                      FROM request q
                     WHERE q.downstream_pool_id = h.downstream_pool_id
                       AND q.status = 'queued'
                       AND q.mode = 'async'
                       AND (q.not_before IS NULL OR q.not_before <= $2)
                       AND q.request_id <> ALL($3)
                     ORDER BY q.prioritas_efektif, q.dispatch_key
                     LIMIT {KANDIDAT_PER_SUMBER}) t
         )
         SELECT r.request_id, r.attempt_count, r.downstream_pool_id, r.upstream_pool_id,
                {pool_antre} AS pool_antre
           FROM request r
          WHERE r.request_id IN (SELECT request_id FROM teratas)
            AND r.status = 'queued'
          ORDER BY r.prioritas_efektif, r.dispatch_key
          LIMIT 1
          FOR UPDATE OF r SKIP LOCKED",
        pool_antre = sql_pool_antre()
    )
}

/// Satu baris hasil [`sql_calon_rute`].
#[derive(sqlx::FromRow)]
struct Calon {
    request_id: Uuid,
    attempt_count: i32,
    downstream_pool_id: Uuid,
    /// Akun percobaan sebelumnya; NULL untuk request yang belum pernah di-dispatch (EN-04).
    upstream_pool_id: Option<Uuid>,
    /// Akun yang kini memegang `antre` request ini.
    pool_antre: Option<Uuid>,
}

/// Menjalankan satu putaran dispatcher atas semua downstream pool yang punya rute aktif.
///
/// `Err` hanya untuk kegagalan PostgreSQL yang membuat putaran tidak bisa
/// dilanjutkan. Redis yang tidak siap bukan error: putaran berhenti dan
/// [`RingkasanPutaran::redis_tidak_siap`] diisi (fail-closed, §5).
///
/// Setiap iterasi menghabiskan satu hal: mengirim satu request, melewati satu request, atau memblokir satu akun atau
/// downstream pool. Karena itu putaran selalu berakhir, tidak berputar pada request yang tidak bisa dikirim.
pub async fn jalankan_putaran<K, P>(
    db: &PgPool,
    kuota: &K,
    publisher: &P,
    jeda: &dyn SumberJeda,
    pemilih: &PemilihDispatch<'_>,
    konf: &KonfigurasiPutaran,
    sekarang: DateTime<Utc>,
) -> Result<RingkasanPutaran, String>
where
    K: KuotaStore,
    P: JobPublisher,
{
    let mulai = Instant::now();
    let mut ringkasan = RingkasanPutaran::default();
    let baris_pool = sqlx::query(SQL_POOL)
        .fetch_all(db)
        .await
        .map_err(|e| format!("baca upstream_pool: {e}"))?;
    let mut pool: HashMap<Uuid, PoolDispatch> = HashMap::new();
    for baris in &baris_pool {
        match pool_dari_baris(baris, sekarang) {
            Ok(p) => {
                pool.insert(p.id, p);
            }
            Err(galat) => {
                tracing::warn!(galat = %galat, "konfigurasi upstream pool tidak sah; pool dilewati");
            }
        }
    }
    let baris_rute = sqlx::query(SQL_RUTE_AKTIF)
        .fetch_all(db)
        .await
        .map_err(|e| format!("baca downstream_pool_rute: {e}"))?;
    let rute = muat_rute(&baris_rute);
    let sql = sql_calon_rute();

    // Akun yang boleh dipakai putaran ini: konfigurasinya sah dan lolos saringan.
    let boleh = |id: &Uuid| {
        pool.contains_key(id)
            && konf
                .saring_pool
                .as_ref()
                .is_none_or(|saring| saring.contains(id))
    };
    let mut diblokir_akun: HashSet<Uuid> = HashSet::new();
    let mut istirahat_akun: HashSet<Uuid> = HashSet::new();
    let mut diblokir_dp_lain: HashSet<Uuid> = HashSet::new();
    let mut dikirim_akun: HashMap<Uuid, usize> = HashMap::new();
    let mut lewati: Vec<Uuid> = Vec::new();

    while mulai.elapsed() < konf.batas_waktu {
        // Downstream pool tanpa akun yang masih bisa dipakai bukan kandidat; request-nya tetap `queued`.
        let mut diblokir_dp: Vec<Uuid> = rute
            .iter()
            .filter(|(id, r)| {
                !r.akun.iter().any(|a| {
                    boleh(&a.upstream_pool_id)
                        && !terblokir(
                            &diblokir_akun,
                            &istirahat_akun,
                            r.akun.len() >= 2,
                            &a.upstream_pool_id,
                        )
                }) || diblokir_dp_lain.contains(*id)
            })
            .map(|(id, _)| *id)
            .collect();
        // Downstream pool yang tidak ada di `rute` (rute aktif sesudah dibaca) hanya ada di `diblokir_dp_lain`; tanpa
        // ikut `$1`, request teratasnya dipilih, dilewati, dan dipilih lagi sampai batas waktu, dan pool lain kelaparan.
        diblokir_dp.extend(diblokir_dp_lain.iter().copied());

        let mut tx = db.begin().await.map_err(|e| e.to_string())?;
        let calon: Option<Calon> = sqlx::query_as(sqlx::AssertSqlSafe(sql.as_str()))
            .bind(diblokir_dp.as_slice())
            .bind(sekarang)
            .bind(lewati.as_slice())
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| format!("pilih request queued: {e}"))?;
        let Some(Calon {
            request_id,
            attempt_count,
            downstream_pool_id: dp,
            upstream_pool_id: akun_lama,
            pool_antre,
        }) = calon
        else {
            break;
        };
        let Some(rd) = rute.get(&dp) else {
            // Rute ditambahkan sesudah rute dibaca: downstream pool ini dilihat putaran berikutnya.
            diblokir_dp_lain.insert(dp);
            continue;
        };
        // Request yang dipaku ke akun di luar saringan milik uji atau operasi lain.
        if let (Some(saring), Some(lama)) = (&konf.saring_pool, akun_lama)
            && !saring.contains(&lama)
        {
            lewati.push(request_id);
            continue;
        }
        let tersedia: Vec<RuteAkun> = rd
            .akun
            .iter()
            .copied()
            .filter(|a| {
                boleh(&a.upstream_pool_id)
                    && !terblokir(
                        &diblokir_akun,
                        &istirahat_akun,
                        rd.akun.len() >= 2,
                        &a.upstream_pool_id,
                    )
            })
            .collect();
        let urut: Vec<Uuid> = if tersedia.len() > 1 {
            // Anti-afinitas: percobaan ke-2 dan seterusnya menghindari akun percobaan sebelumnya (D5 butir 5).
            let hindari = if attempt_count > 0 { akun_lama } else { None };
            urutkan_rute(
                rd.strategi,
                &tersedia,
                pemilih.kursor.ambil(dp),
                pemilih.acak,
                hindari,
            )
        } else {
            tersedia.iter().map(|a| a.upstream_pool_id).collect()
        };
        // Skrip `_rute` hanya untuk downstream pool dengan dua rute aktif atau lebih (D4 butir 5): dihitung dari
        // konfigurasi, bukan dari akun yang tersisa sesudah pemblokiran.
        let multi = rd.akun.len() >= 2;
        let nomor = i64::from(attempt_count) + 1;

        // Akun pertama dalam urutan hanya `utama` bila tidak ada akun rute aktif yang sudah dikeluarkan putaran ini
        // (ditolak atau terblokir): selain itu pemberian token itu limpahan (metrik `poolrouter_rute_pilih_total`).
        let semua_masuk_urutan = tersedia.len()
            == rd
                .akun
                .iter()
                .filter(|a| boleh(&a.upstream_pool_id))
                .count();
        let mut dipilih: Option<Uuid> = None;
        let mut ada_lewati = false;
        for (indeks, akun) in urut.into_iter().enumerate() {
            let Some(p) = pool.get(&akun) else {
                continue;
            };
            let permintaan = PermintaanToken {
                request_id: request_id.to_string(),
                nomor_percobaan: nomor,
                sync: false,
                maks_konkurensi: p.parameter.maks_konkurensi,
                ttl_slot_mikro: p.parameter.ttl_slot_mikro(),
                rasio_retry: p.rasio_retry,
                retry_min: p.retry_min,
                porsi_sync: p.porsi_sync,
                jendela_rate: p.parameter.jendela_rate.clone(),
            };
            let mut probe = false;
            let hasil = if multi {
                kuota
                    .ambil_token_rute(&p.konteks, &permintaan)
                    .await
                    .map(|h| {
                        probe = h.probe;
                        h.hasil
                    })
            } else {
                kuota.ambil_token(&p.konteks, &permintaan).await
            };
            let hasil = match hasil {
                Ok(h) => h,
                Err(GalatStore::BelumSiap | GalatStore::Redis(_)) => {
                    // Fail-closed: tidak ada token tanpa Redis yang siap.
                    ringkasan.redis_tidak_siap = true;
                    return Ok(ringkasan);
                }
                Err(galat) => {
                    tracing::warn!(upstream_pool_id = %akun, galat = %galat, "skrip token menolak argumen; pool dilewati");
                    diblokir_akun.insert(akun);
                    continue;
                }
            };
            match putuskan_token(&hasil, attempt_count) {
                KeputusanToken::Kirim => {
                    let peran = if probe {
                        PeranRute::Probe
                    } else if indeks == 0 && semua_masuk_urutan {
                        PeranRute::Utama
                    } else {
                        PeranRute::Limpahan
                    };
                    // Hanya jalur multi rute: downstream pool satu rute memakai skrip F0 dan tidak menghitung apa pun.
                    if multi {
                        rute_pilih(dp, akun, peran);
                    }
                    dipilih = Some(akun);
                    break;
                }
                KeputusanToken::Lewati => ada_lewati = true,
                KeputusanToken::BlokirAkun => {
                    // Rate dan akun istirahat pulih sendiri: jadi lama tidur loop bila tidak ada yang terkirim.
                    if let HasilToken::RateLimit(s) | HasilToken::AkunIstirahat(s) = &hasil {
                        let t = s.tunggu_mikro.max(0);
                        ringkasan.tunggu_mikro =
                            Some(ringkasan.tunggu_mikro.map_or(t, |lama| lama.min(t)));
                    }
                    if matches!(hasil, HasilToken::AkunIstirahat(_)) {
                        istirahat_akun.insert(akun);
                    } else {
                        diblokir_akun.insert(akun);
                    }
                }
            }
        }
        let Some(akun) = dipilih else {
            if ada_lewati {
                // Tidak ada akun yang memberi token retry: lewati request ini saja, request lain tetap jalan.
                lewati.push(request_id);
                ringkasan.dilewati_retry += 1;
            }
            // Transaksi dibuang: kunci baris dilepas. Akun yang menolak sudah terblokir, jadi iterasi berikutnya
            // tidak memilih request ini lagi lewat akun itu.
            continue;
        };

        if let Err(galat) = tandai_dispatched(tx, request_id, akun, sekarang).await {
            // Token sudah memegang slot; lepas supaya kapasitas tidak
            // tertahan sampai TTL (D1.5).
            let _ = kuota
                .lepas_slot(
                    &akun.to_string(),
                    &request_id.to_string(),
                    nomor,
                    AsalLepas::Dispatcher,
                )
                .await;
            return Err(galat);
        }

        // Booking `antre` pindah sesudah commit dan SEBELUM publish: klaim worker mengurangi counter akun dispatch,
        // jadi counter itu harus sudah memuat request ini (ADR-0014 D7 butir 3).
        if let Some(pemegang) = pool_antre
            && pemegang != akun
        {
            pindah_antre(kuota, request_id, pemegang, akun).await;
        }

        if let Err(galat) = publisher
            .publish(&nama_antrean_upstream(akun), request_id)
            .await
        {
            ringkasan.publish_gagal += 1;
            tracing::warn!(upstream_pool_id = %akun, galat = %galat, "publish gagal sesudah commit; reconciler akan memulihkan");
        }
        ringkasan.dikirim.push(request_id);
        let terkirim = dikirim_akun.entry(akun).or_default();
        *terkirim += 1;
        if *terkirim >= konf.batas_per_pool {
            diblokir_akun.insert(akun);
        }

        if let Some(p) = pool.get(&akun) {
            let (jeda_min, jeda_maks) = p.parameter.rentang_jeda_mikro();
            let jeda_mikro = jeda.jeda_mikro(jeda_min, jeda_maks);
            if jeda_mikro > 0 {
                tokio::time::sleep(Duration::from_micros(jeda_mikro as u64)).await;
            }
        }
    }
    Ok(ringkasan)
}

/// Apakah akun tidak boleh dipakai lagi untuk downstream pool ini di putaran ini. `diblokir` berlaku untuk semua
/// downstream pool (penolakan skrip F0). `istirahat` hanya dihasilkan skrip `_rute`, jadi hanya berlaku untuk downstream
/// pool multi rute: downstream pool satu rute memakai skrip F0 yang tidak membaca kesehatan, dan akun yang sama tetap
/// melayaninya (ADR-0014 D4 butir 5, R-1).
fn terblokir(
    diblokir: &HashSet<Uuid>,
    istirahat: &HashSet<Uuid>,
    multi: bool,
    akun: &Uuid,
) -> bool {
    diblokir.contains(akun) || (multi && istirahat.contains(akun))
}

/// Batas satu perintah Redis (§5a.4), sama dengan koreksi `antre` worker.
const BATAS_REDIS: Duration = Duration::from_millis(250);

/// Memindahkan booking `antre` dari akun yang memegangnya ke akun dispatch: `-1` lalu `+1`, masing-masing best-effort
/// dengan batas 250 ms (ADR-0014 D7 butir 3). Gagal tidak membatalkan dispatch; rebuild membaca fakta yang sama dari
/// PostgreSQL dan membetulkan drift.
async fn pindah_antre<K: KuotaStore>(kuota: &K, request_id: Uuid, dari: Uuid, ke: Uuid) {
    for (akun, delta) in [(dari, -1), (ke, 1)] {
        match tokio::time::timeout(BATAS_REDIS, kuota.ubah_antre(&akun.to_string(), delta)).await {
            Ok(Ok(_)) => {}
            Ok(Err(galat)) => {
                tracing::warn!(%request_id, upstream_pool_id = %akun, galat = %galat, "dispatcher: pindah booking antre gagal");
            }
            Err(_) => {
                tracing::warn!(%request_id, upstream_pool_id = %akun, "dispatcher: pindah booking antre melewati 250 ms");
            }
        }
    }
}

/// Compare-and-set `queued → dispatched` + history, lalu commit.
async fn tandai_dispatched(
    mut tx: sqlx::Transaction<'_, sqlx::Postgres>,
    request_id: Uuid,
    pool_id: Uuid,
    sekarang: DateTime<Utc>,
) -> Result<(), String> {
    let n = sqlx::query(
        "UPDATE request
            SET status = 'dispatched', upstream_pool_id = $2, dispatched_at = $3
          WHERE request_id = $1 AND status = 'queued'",
    )
    .bind(request_id)
    .bind(pool_id)
    .bind(sekarang)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("transisi dispatched: {e}"))?
    .rows_affected();
    if n != 1 {
        return Err(format!(
            "compare-and-set dispatched nol baris untuk {request_id}"
        ));
    }
    catat_history(&mut tx, request_id, "queued", "dispatched", None, None)
        .await
        .map_err(|e| format!("history dispatched: {e}"))?;
    tx.commit()
        .await
        .map_err(|e| format!("commit dispatched: {e}"))
}

/// Loop dispatcher selama proses ini leader (dipanggil dari `main.rs`).
///
/// Berjalan di task sendiri, terpisah dari penjadwal 10 s, supaya dispatch
/// mengikuti rate pool, bukan kadens siklus. Leader lock diperiksa sebelum
/// setiap putaran; putaran dibatasi [`KonfigurasiPutaran::batas_waktu`], jadi
/// leader yang kehilangan lock berhenti mengirim paling lambat satu putaran
/// kemudian (AC-4).
pub async fn jalankan_loop_dispatcher<P: JobPublisher>(
    leader: std::sync::Arc<dyn crate::leader::Leader>,
    db: PgPool,
    redis: redis::Client,
    publisher: P,
    berhenti: tokio_util::sync::CancellationToken,
) {
    let jeda = JedaAwsLc::baru();
    let konf = KonfigurasiPutaran::default();
    // Kursor `round_robin` hidup selama loop ini, bukan per putaran.
    let acak = AcakRuteAwsLc;
    let kursor = KursorRute::baru();
    let pemilih = PemilihDispatch {
        acak: &acak,
        kursor: &kursor,
    };
    loop {
        if berhenti.is_cancelled() || !leader.masih_leader().await {
            tracing::warn!("dispatcher berhenti: bukan leader atau proses berhenti");
            return;
        }
        let tidur = match crate::kuota_redis(&redis).await {
            None => Duration::from_secs(1),
            Some(kuota) => {
                match jalankan_putaran(&db, &kuota, &publisher, &jeda, &pemilih, &konf, Utc::now())
                    .await
                {
                    Ok(r) if r.redis_tidak_siap => Duration::from_secs(1),
                    Ok(r) if !r.dikirim.is_empty() => Duration::ZERO,
                    Ok(r) => r
                        .tunggu_mikro
                        .map(|t| Duration::from_micros(t.clamp(10_000, 1_000_000) as u64))
                        .unwrap_or(Duration::from_secs(1)),
                    Err(galat) => {
                        tracing::error!(galat = %galat, "putaran dispatcher gagal");
                        Duration::from_secs(1)
                    }
                }
            }
        };
        tokio::select! {
            () = berhenti.cancelled() => return,
            () = tokio::time::sleep(tidur) => {}
        }
    }
}

#[cfg(test)]
mod uji {
    use super::*;
    use poolrouter_core::kuota::store::StatusToken;

    fn s() -> StatusToken {
        StatusToken {
            terpakai: 0,
            slot_aktif: 0,
            kedaluwarsa: 0,
            tunggu_mikro: 0,
            isi: 0,
            isi_porsi: 0,
        }
    }

    #[test]
    fn retry_budget_habis_hanya_melewati_request_menunggu_retry() {
        assert_eq!(
            putuskan_token(&HasilToken::RetryBudgetHabis(s()), 1),
            KeputusanToken::Lewati
        );
        assert_eq!(
            putuskan_token(&HasilToken::RetryBudgetHabis(s()), 0),
            KeputusanToken::BlokirAkun
        );
        assert_eq!(
            putuskan_token(&HasilToken::Diberikan(s()), 2),
            KeputusanToken::Kirim
        );
        for h in [
            HasilToken::KuotaHabis(s()),
            HasilToken::KonkurensiPenuh(s()),
            HasilToken::PorsiSyncHabis(s()),
            HasilToken::RateLimit(s()),
            HasilToken::SlotGanda(s()),
            HasilToken::AnggaranHabis(s()),
        ] {
            assert_eq!(putuskan_token(&h, 0), KeputusanToken::BlokirAkun, "{h:?}");
        }
    }

    /// ADR-0014: the account refuses, so that account is blocked for the round, like any other account-wide refusal.
    #[test]
    fn akun_istirahat_memblokir_akun_di_putaran_ini() {
        for attempt_count in [0, 1, 3] {
            assert_eq!(
                putuskan_token(&HasilToken::AkunIstirahat(s()), attempt_count),
                KeputusanToken::BlokirAkun
            );
        }
    }

    #[test]
    fn kuota_efektif_dibulatkan_ke_bawah_tanpa_galat_float() {
        assert_eq!(kuota_efektif(10_000, "0.010"), Some(9_900));
        assert_eq!(kuota_efektif(1_000, "0.001"), Some(999));
        assert_eq!(kuota_efektif(7, "0.200"), Some(5));
        assert_eq!(kuota_efektif(1, "0.200"), None, "kuota efektif nol ditolak");
        assert_eq!(kuota_efektif(100, "x"), None);
    }

    #[test]
    fn jeda_selalu_di_dalam_slot() {
        let acak = JedaAwsLc::baru();
        for _ in 0..1_000 {
            let j = acak.jeda_mikro(0, 100_000);
            assert!((0..=100_000).contains(&j));
        }
        assert_eq!(acak.jeda_mikro(0, 0), 0);
        assert_eq!(JedaTetap(500).jeda_mikro(0, 100), 100);
        assert_eq!(JedaTetap(50).jeda_mikro(0, 100), 50);
    }

    /// ARC-233: jeda tidak pernah di bawah batas bawah (`jeda_min`).
    #[test]
    fn jeda_tidak_di_bawah_min() {
        let acak = JedaAwsLc::baru();
        for _ in 0..1_000 {
            let j = acak.jeda_mikro(80_000, 100_000);
            assert!((80_000..=100_000).contains(&j), "jeda {j} di luar rentang");
        }
        assert_eq!(acak.jeda_mikro(100_000, 100_000), 100_000, "min = maks");
        assert_eq!(JedaTetap(0).jeda_mikro(80_000, 100_000), 80_000);
        assert_eq!(JedaTetap(90_000).jeda_mikro(80_000, 100_000), 90_000);
        assert_eq!(JedaTetap(500_000).jeda_mikro(80_000, 100_000), 100_000);
    }
}
