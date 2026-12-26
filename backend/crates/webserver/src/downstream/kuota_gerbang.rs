//! Pintu kuota webserver: kuota intake, limiter penolakan, token sync, counter
//! percobaan, dan pelepasan slot, lewat [`KuotaRedis`] (ADR-0001 rev 15 §5,
//! §5a.1, §5a.2).
//!
//! `KuotaStore` memakai `impl Future`, jadi tidak bisa menjadi trait object.
//! [`GerbangKuota`] adalah seam yang bisa: handler memegang
//! `Arc<dyn GerbangKuota>`, produksi memakai [`KuotaRedisMalas`], uji router
//! memakai [`fake::FakeKuota`].
//!
//! Fail-closed: galat transport, `belum_siap`, argumen ditolak skrip, dan
//! perintah yang melewati batas 250 ms (§5a.4) semuanya menjadi
//! [`RedisTidakSiap`]. Tidak ada jalur yang mengubahnya menjadi "kuota ada".

use std::sync::{Arc, Mutex};
use std::time::Duration;

use poolrouter_core::kuota::metrik::Komponen;
use poolrouter_core::kuota::store::{
    AsalLepas, Bacaan, HasilIntake, HasilPenolakan, HasilTambah, HasilToken, HasilTokenRute,
    KonteksKuota, KuotaRedis, KuotaStore, PermintaanToken,
};
use poolrouter_core::rute::sehat::{HasilSehat, KonfigurasiSehat, StatusSehat, TransisiSehat};
use redis::aio::ConnectionManager;

use super::downstream_sesi::Fut;

/// Batas satu perintah Redis (§5a.4). Lewat batas = Redis tidak tersedia.
pub const BATAS_REDIS: Duration = Duration::from_millis(250);

/// Redis tidak bisa memberi keputusan. Selalu 503 `layanan_tidak_tersedia`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RedisTidakSiap;

pub type HasilKuota<T> = Result<T, RedisTidakSiap>;

pub trait GerbangKuota: Send + Sync + 'static {
    fn intake(
        &self,
        ctx: KonteksKuota,
        sync: bool,
        client_id: String,
    ) -> Fut<'_, HasilKuota<HasilIntake>>;

    fn penolakan(
        &self,
        client_id: String,
        isi_ulang_mikro: i64,
        burst: i64,
    ) -> Fut<'_, HasilKuota<HasilPenolakan>>;

    fn token(&self, ctx: KonteksKuota, p: PermintaanToken) -> Fut<'_, HasilKuota<HasilToken>>;

    /// Intake and token of a downstream pool with two or more active routes: the F0 gates plus the account's health
    /// (ADR-0014 D4). A pool with one route keeps [`Self::intake`] and [`Self::token`].
    fn intake_rute(
        &self,
        ctx: KonteksKuota,
        sync: bool,
        client_id: String,
    ) -> Fut<'_, HasilKuota<HasilIntake>>;

    fn token_rute(
        &self,
        ctx: KonteksKuota,
        p: PermintaanToken,
    ) -> Fut<'_, HasilKuota<HasilTokenRute>>;

    fn tambah(
        &self,
        ctx: KonteksKuota,
        request_id: String,
        nomor: i64,
    ) -> Fut<'_, HasilKuota<HasilTambah>>;

    fn lepas(&self, pool_id: String, request_id: String, nomor: i64) -> Fut<'_, HasilKuota<bool>>;

    fn baca(&self, ctx: KonteksKuota) -> Fut<'_, HasilKuota<Bacaan>>;

    /// Records what one returned call means for the account's health (ADR-0014 D3). `member` is the slot member of the call
    /// (`<request_id>:<nomor>`). The caller treats every error as "learned nothing": it never changes the response.
    fn catat_sehat(
        &self,
        pool_id: String,
        member: String,
        hasil: HasilSehat,
        konf: KonfigurasiSehat,
        jitter_permil: u32,
    ) -> Fut<'_, HasilKuota<Option<TransisiSehat>>>;
}

/// [`KuotaRedis`] yang dibuat saat dipakai pertama kali. Redis yang mati saat
/// webserver start tidak menggagalkan proses; request menjawab 503 sampai
/// koneksi dan `run_id` terbaca.
pub struct KuotaRedisMalas {
    client: redis::Client,
    isi: Mutex<Option<KuotaRedis<ConnectionManager>>>,
}

impl KuotaRedisMalas {
    pub fn baru(client: redis::Client) -> Arc<Self> {
        Arc::new(Self {
            client,
            isi: Mutex::new(None),
        })
    }

    async fn store(&self) -> HasilKuota<KuotaRedis<ConnectionManager>> {
        if let Some(s) = self.isi.lock().ok().and_then(|g| g.clone()) {
            return Ok(s);
        }
        let buat = async {
            let cm = ConnectionManager::new(self.client.clone())
                .await
                .map_err(|_| RedisTidakSiap)?;
            KuotaRedis::baru(cm)
                .await
                .map(|s| s.dengan_komponen(Komponen::Webserver))
                .map_err(|_| RedisTidakSiap)
        };
        let s = tokio::time::timeout(BATAS_REDIS * 4, buat)
            .await
            .map_err(|_| RedisTidakSiap)??;
        if let Ok(mut g) = self.isi.lock() {
            *g = Some(s.clone());
        }
        Ok(s)
    }
}

impl KuotaRedisMalas {
    /// Kesehatan akun yang tersimpan, untuk admin API (ADR-0014 D3). Bukan bagian [`GerbangKuota`]:
    /// jalur downstream tidak membacanya lewat seam ini.
    pub async fn baca_sehat(&self, pool_id: &str) -> HasilKuota<StatusSehat> {
        let s = self.store().await?;
        dengan_batas(s.baca_sehat(pool_id)).await
    }

    /// Lupakan kesehatan akun supaya pemutusnya mulai dari awal (secret override baru atau dicabut,
    /// ADR-0014 D2 butir 9).
    pub async fn hapus_sehat(&self, pool_id: &str) -> HasilKuota<()> {
        let s = self.store().await?;
        dengan_batas(s.hapus_sehat(pool_id)).await
    }
}

/// Satu perintah dengan batas waktu; galat apa pun menjadi [`RedisTidakSiap`].
async fn dengan_batas<T, E>(f: impl std::future::Future<Output = Result<T, E>>) -> HasilKuota<T> {
    match tokio::time::timeout(BATAS_REDIS, f).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(_)) | Err(_) => Err(RedisTidakSiap),
    }
}

impl GerbangKuota for KuotaRedisMalas {
    fn intake(
        &self,
        ctx: KonteksKuota,
        sync: bool,
        client_id: String,
    ) -> Fut<'_, HasilKuota<HasilIntake>> {
        Box::pin(async move {
            let s = self.store().await?;
            dengan_batas(s.intake(&ctx, sync, &client_id)).await
        })
    }

    fn penolakan(
        &self,
        client_id: String,
        isi_ulang_mikro: i64,
        burst: i64,
    ) -> Fut<'_, HasilKuota<HasilPenolakan>> {
        Box::pin(async move {
            let s = self.store().await?;
            dengan_batas(s.ambil_token_penolakan(&client_id, isi_ulang_mikro, burst)).await
        })
    }

    fn token(&self, ctx: KonteksKuota, p: PermintaanToken) -> Fut<'_, HasilKuota<HasilToken>> {
        Box::pin(async move {
            let s = self.store().await?;
            dengan_batas(s.ambil_token(&ctx, &p)).await
        })
    }

    fn intake_rute(
        &self,
        ctx: KonteksKuota,
        sync: bool,
        client_id: String,
    ) -> Fut<'_, HasilKuota<HasilIntake>> {
        Box::pin(async move {
            let s = self.store().await?;
            dengan_batas(s.intake_rute(&ctx, sync, &client_id)).await
        })
    }

    fn token_rute(
        &self,
        ctx: KonteksKuota,
        p: PermintaanToken,
    ) -> Fut<'_, HasilKuota<HasilTokenRute>> {
        Box::pin(async move {
            let s = self.store().await?;
            dengan_batas(s.ambil_token_rute(&ctx, &p)).await
        })
    }

    fn tambah(
        &self,
        ctx: KonteksKuota,
        request_id: String,
        nomor: i64,
    ) -> Fut<'_, HasilKuota<HasilTambah>> {
        Box::pin(async move {
            let s = self.store().await?;
            dengan_batas(s.tambah_attempts(&ctx, &request_id, nomor)).await
        })
    }

    fn lepas(&self, pool_id: String, request_id: String, nomor: i64) -> Fut<'_, HasilKuota<bool>> {
        Box::pin(async move {
            let s = self.store().await?;
            dengan_batas(s.lepas_slot(&pool_id, &request_id, nomor, AsalLepas::Kas)).await
        })
    }

    fn baca(&self, ctx: KonteksKuota) -> Fut<'_, HasilKuota<Bacaan>> {
        Box::pin(async move {
            let s = self.store().await?;
            dengan_batas(s.baca(&ctx)).await
        })
    }

    fn catat_sehat(
        &self,
        pool_id: String,
        member: String,
        hasil: HasilSehat,
        konf: KonfigurasiSehat,
        jitter_permil: u32,
    ) -> Fut<'_, HasilKuota<Option<TransisiSehat>>> {
        Box::pin(async move {
            let s = self.store().await?;
            dengan_batas(s.catat_sehat(&pool_id, &member, &hasil, &konf, jitter_permil)).await
        })
    }
}

pub mod fake {
    //! Kuota di memori untuk uji router. Menghitung setiap panggilan supaya uji
    //! bisa membuktikan bahwa replay idempoten dan polling tidak menyentuh
    //! Redis (AC-11, AC-16).

    use std::collections::HashMap;

    use poolrouter_core::kuota::store::StatusToken;

    use super::*;

    #[derive(Debug, Default)]
    pub struct Hitungan {
        pub intake: u32,
        pub penolakan: u32,
        pub token: u32,
        pub tambah: u32,
        pub lepas: u32,
        /// Panggilan skrip `_rute` (ADR-0014): downstream pool satu rute tidak boleh menyentuhnya.
        pub intake_rute: u32,
        pub token_rute: u32,
    }

    /// Jawaban terskrip satu akun (upstream pool). Setiap daftar dipakai dari depan dan elemen terakhirnya
    /// berulang tanpa batas; daftar kosong berarti perilaku bawaan [`FakeKuota`].
    #[derive(Debug, Default, Clone)]
    pub struct SkripAkun {
        pub intake: Vec<HasilIntake>,
        pub token: Vec<HasilToken>,
        /// Token yang diberikan akun ini adalah probe half-open.
        pub probe: bool,
        /// Jawaban `baca` (`Retry-After` kuota, detik); bawaan 42.
        pub retry_after_kuota: Option<u64>,
    }

    fn ambil_skrip<T: Clone>(daftar: &mut Vec<T>) -> Option<T> {
        match daftar.len() {
            0 => None,
            1 => Some(daftar[0].clone()),
            _ => Some(daftar.remove(0)),
        }
    }

    pub struct FakeKuota {
        pub hitung: Mutex<Hitungan>,
        /// Redis mati: semua panggilan [`RedisTidakSiap`].
        pub mati: Mutex<bool>,
        /// Sisa token limiter penolakan; 0 berarti `Dibatasi`.
        pub token_penolakan: Mutex<i64>,
        /// Sisa kuota intake; 0 berarti `KuotaHabis`.
        pub kuota: Mutex<i64>,
        /// Jawaban token sync berikutnya; `None` berarti diberikan.
        pub token_ditolak: Mutex<Option<HasilToken>>,
        /// Jawaban terskrip per upstream pool (`pool_id`); akun tanpa skrip mengikuti bidang di atas.
        pub skrip: Mutex<HashMap<String, SkripAkun>>,
        /// `(pool_id, jenis)` setiap panggilan intake, token, dan baca, sesuai urutan datangnya.
        pub panggilan: Mutex<Vec<(String, &'static str)>>,
        /// `(pool_id, member, hasil)` setiap pencatatan kesehatan, sesuai urutan datangnya.
        pub sehat: Mutex<Vec<(String, String, HasilSehat)>>,
    }

    impl FakeKuota {
        pub fn baru() -> Arc<Self> {
            Arc::new(Self {
                hitung: Mutex::new(Hitungan::default()),
                mati: Mutex::new(false),
                token_penolakan: Mutex::new(20),
                kuota: Mutex::new(1_000),
                token_ditolak: Mutex::new(None),
                skrip: Mutex::new(HashMap::new()),
                panggilan: Mutex::new(Vec::new()),
                sehat: Mutex::new(Vec::new()),
            })
        }

        /// Memasang skrip satu akun.
        pub fn atur(&self, upstream_pool_id: uuid::Uuid, skrip: SkripAkun) {
            self.skrip
                .lock()
                .unwrap()
                .insert(upstream_pool_id.to_string(), skrip);
        }

        /// `(pool_id, jenis)` yang sudah tercatat, untuk memeriksa urutan akun yang ditanya.
        pub fn urutan_panggilan(&self) -> Vec<(String, &'static str)> {
            self.panggilan.lock().unwrap().clone()
        }

        fn cek(&self) -> HasilKuota<()> {
            if *self.mati.lock().unwrap() {
                Err(RedisTidakSiap)
            } else {
                Ok(())
            }
        }

        fn catat(&self, pool_id: &str, jenis: &'static str) {
            self.panggilan
                .lock()
                .unwrap()
                .push((pool_id.to_owned(), jenis));
        }

        fn jawab_intake(&self, ctx: &KonteksKuota) -> HasilIntake {
            let skrip = self
                .skrip
                .lock()
                .unwrap()
                .get_mut(&ctx.pool_id)
                .and_then(|a| ambil_skrip(&mut a.intake));
            if let Some(h) = skrip {
                return h;
            }
            let mut k = self.kuota.lock().unwrap();
            if *k <= 0 {
                return HasilIntake::KuotaHabis {
                    terpakai: 0,
                    antre: 0,
                };
            }
            *k -= 1;
            HasilIntake::Lolos {
                terpakai: 0,
                antre: 0,
            }
        }

        fn jawab_token(&self, ctx: &KonteksKuota) -> (HasilToken, bool) {
            let (skrip, probe) = {
                let mut semua = self.skrip.lock().unwrap();
                match semua.get_mut(&ctx.pool_id) {
                    Some(a) => (ambil_skrip(&mut a.token), a.probe),
                    None => (None, false),
                }
            };
            let hasil = skrip.unwrap_or_else(|| {
                self.token_ditolak
                    .lock()
                    .unwrap()
                    .clone()
                    .unwrap_or(HasilToken::Diberikan(status_token(0)))
            });
            (hasil, probe)
        }
    }

    pub fn status_token(tunggu_mikro: i64) -> StatusToken {
        StatusToken {
            terpakai: 0,
            slot_aktif: 0,
            kedaluwarsa: 0,
            tunggu_mikro,
            isi: 0,
            isi_porsi: 0,
        }
    }

    impl GerbangKuota for FakeKuota {
        fn intake(
            &self,
            ctx: KonteksKuota,
            _sync: bool,
            _client_id: String,
        ) -> Fut<'_, HasilKuota<HasilIntake>> {
            Box::pin(async move {
                self.cek()?;
                self.hitung.lock().unwrap().intake += 1;
                self.catat(&ctx.pool_id, "intake");
                Ok(self.jawab_intake(&ctx))
            })
        }

        fn intake_rute(
            &self,
            ctx: KonteksKuota,
            _sync: bool,
            _client_id: String,
        ) -> Fut<'_, HasilKuota<HasilIntake>> {
            Box::pin(async move {
                self.cek()?;
                self.hitung.lock().unwrap().intake_rute += 1;
                self.catat(&ctx.pool_id, "intake_rute");
                Ok(self.jawab_intake(&ctx))
            })
        }

        fn penolakan(
            &self,
            _client_id: String,
            _isi_ulang_mikro: i64,
            _burst: i64,
        ) -> Fut<'_, HasilKuota<HasilPenolakan>> {
            Box::pin(async move {
                self.cek()?;
                self.hitung.lock().unwrap().penolakan += 1;
                let mut t = self.token_penolakan.lock().unwrap();
                if *t <= 0 {
                    return Ok(HasilPenolakan::Dibatasi {
                        tunggu_mikro: 1_500_000,
                    });
                }
                *t -= 1;
                Ok(HasilPenolakan::Lolos { sisa_token: *t })
            })
        }

        fn token(&self, ctx: KonteksKuota, _p: PermintaanToken) -> Fut<'_, HasilKuota<HasilToken>> {
            Box::pin(async move {
                self.cek()?;
                self.hitung.lock().unwrap().token += 1;
                self.catat(&ctx.pool_id, "token");
                Ok(self.jawab_token(&ctx).0)
            })
        }

        fn token_rute(
            &self,
            ctx: KonteksKuota,
            _p: PermintaanToken,
        ) -> Fut<'_, HasilKuota<HasilTokenRute>> {
            Box::pin(async move {
                self.cek()?;
                self.hitung.lock().unwrap().token_rute += 1;
                self.catat(&ctx.pool_id, "token_rute");
                let (hasil, probe) = self.jawab_token(&ctx);
                let probe = probe && hasil.diberikan();
                Ok(HasilTokenRute { hasil, probe })
            })
        }

        fn tambah(
            &self,
            _ctx: KonteksKuota,
            _request_id: String,
            _nomor: i64,
        ) -> Fut<'_, HasilKuota<HasilTambah>> {
            Box::pin(async move {
                self.cek()?;
                self.hitung.lock().unwrap().tambah += 1;
                Ok(HasilTambah::Dicatat {
                    attempts: 1,
                    terpakai: 1,
                    kuota: 1_000,
                })
            })
        }

        fn lepas(
            &self,
            _pool_id: String,
            _request_id: String,
            _nomor: i64,
        ) -> Fut<'_, HasilKuota<bool>> {
            Box::pin(async move {
                self.cek()?;
                self.hitung.lock().unwrap().lepas += 1;
                Ok(true)
            })
        }

        fn baca(&self, ctx: KonteksKuota) -> Fut<'_, HasilKuota<Bacaan>> {
            Box::pin(async move {
                self.cek()?;
                let retry_after = self
                    .skrip
                    .lock()
                    .unwrap()
                    .get(&ctx.pool_id)
                    .and_then(|a| a.retry_after_kuota)
                    .unwrap_or(42);
                Ok(Bacaan {
                    terpakai: 0,
                    attempts: 0,
                    slot_aktif: 0,
                    retry_after_detik: retry_after,
                })
            })
        }

        fn catat_sehat(
            &self,
            pool_id: String,
            member: String,
            hasil: HasilSehat,
            _konf: KonfigurasiSehat,
            _jitter_permil: u32,
        ) -> Fut<'_, HasilKuota<Option<TransisiSehat>>> {
            Box::pin(async move {
                self.cek()?;
                self.sehat.lock().unwrap().push((pool_id, member, hasil));
                Ok(None)
            })
        }
    }
}
