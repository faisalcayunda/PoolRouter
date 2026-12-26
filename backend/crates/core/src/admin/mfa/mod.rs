//! MFA module: database-backed store for TOTP and recovery codes (AC-5..AC-7, ADR-0011).
//!
//! Callers use [`MfaStore`]; secret values are wrapped in [`NilaiAman`] or opaque
//! types so a log line or panic cannot print them (AC-3).
//!
//! Every change a user makes to their own MFA (enrol, disable, replace recovery codes, step-up)
//! is one transaction in this module: the MFA rows, the other sessions, the stamp of the current
//! session and the `audit_akses` row commit or roll back together.

use std::sync::Arc;

use crate::admin::{NilaiAman, password::verifikasi_password};
use crate::audit::{AksesBaru, Aksi, GalatAudit, Hasil, Pelaku, Penulis, Peran};
use argon2::{Argon2, PasswordHasher};
use chrono::{DateTime, Duration, Utc};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

pub mod kebijakan;
pub(crate) mod metrik;
pub mod totp;

pub use metrik::PerubahanMfa;

/// 10 base32 characters = 50 bits per recovery code.
const PANJANG_KODE_PEMULIHAN: usize = 10;
const JUMLAH_KODE_PEMULIHAN: usize = 10;
/// How long a pending secret may wait for its confirmation code (ADR-0011).
pub const UMUR_PENDAFTARAN: Duration = Duration::minutes(10);

/// Why an MFA operation was refused. Messages never carry a secret, code, or hash.
#[derive(Debug, thiserror::Error)]
pub enum GalatMfa {
    #[error("pengguna tidak terdaftar")]
    PenggunaTidakAda,
    #[error("keadaan MFA tidak cocok")]
    KeadaanTidakCocok,
    #[error("pendaftaran MFA kedaluwarsa")]
    PendaftaranKedaluwarsa,
    #[error("kode tidak cocok")]
    KodeTidakCocok,
    #[error("kode pemulihan sudah dipakai")]
    KodeSudahDipakai,
    #[error("data MFA rusak")]
    DataRusak,
    #[error("sumber acak gagal")]
    AcakGagal,
    #[error("kripto: {0}")]
    Brankas(#[from] crate::secret::GalatBrankas),
    #[error("basis data: {0}")]
    BasisData(#[from] sqlx::Error),
    #[error("audit: {0}")]
    Audit(#[from] GalatAudit),
}

/// A pending MFA secret (base32), shown once before confirmation.
#[derive(Clone)]
pub struct Pendaftaran {
    pub pengguna_id: Uuid,
    /// Secret in base32. `Debug`/`Display` are masked.
    pub rahasia: NilaiAman<String>,
    /// After this instant `konfirmasi` refuses the secret ([`UMUR_PENDAFTARAN`]).
    pub kedaluwarsa_at: DateTime<Utc>,
}

impl Pendaftaran {
    #[must_use]
    pub fn rahasia(&self) -> &str {
        self.rahasia.expose()
    }
}

/// Recovery codes returned at confirmation; display once.
#[derive(Clone)]
pub struct KodePemulihan {
    pub kode: Vec<String>,
}

impl KodePemulihan {
    #[must_use]
    pub fn jumlah(&self) -> usize {
        self.kode.len()
    }

    #[must_use]
    pub fn daftar(&self) -> &[String] {
        &self.kode
    }
}

/// Outcome of a TOTP verification.
#[derive(Debug)]
pub enum HasilVerifikasi {
    Terima { langkah: u64 },
    Tolak(GalatMfa),
}

/// Outcome of using a recovery code.
#[derive(Debug)]
pub enum HasilPemulihan {
    Terima { sisa_kode_pemulihan: i64 },
    Tolak(GalatMfa),
}

/// Who changes their MFA and from where. The audit row and the session handling of a
/// self-service change need all four.
#[derive(Debug, Clone)]
pub struct Konteks {
    pub pengguna_id: Uuid,
    /// The role that authorized the call (goes into the audit row).
    pub peran: Peran,
    /// The session the request came in on: it is kept and stamped, the others are deleted.
    pub sesi_id: Uuid,
    pub sumber_ip: String,
}

/// The proof a user gives with a self-service MFA call.
#[derive(Clone, Copy)]
pub enum Bukti<'a> {
    Totp(&'a str),
    Pemulihan(&'a str),
}

/// Names the kind of proof and never the code: a TOTP code or a recovery code is a credential.
impl std::fmt::Debug for Bukti<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Totp(_) => "Bukti::Totp(***)",
            Self::Pemulihan(_) => "Bukti::Pemulihan(***)",
        })
    }
}

/// Whether the user has TOTP and since when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeadaanMfa {
    pub aktif: bool,
    pub dikonfirmasi_at: Option<DateTime<Utc>>,
}

/// PostgreSQL-backed MFA store.
#[derive(Clone)]
pub struct MfaStore {
    pub pool: PgPool,
    pub brankas: Arc<crate::secret::Brankas>,
}

impl MfaStore {
    #[must_use]
    pub fn baru(pool: PgPool, brankas: crate::secret::Brankas) -> Self {
        Self {
            pool,
            brankas: Arc::new(brankas),
        }
    }

    /// Create a pending 160-bit secret, valid for [`UMUR_PENDAFTARAN`] from `sekarang`. Replaces an
    /// existing pending registration; refuses to downgrade an already-active one (removal is
    /// `nonaktifkan`, or `mfa reset` for an admin acting for someone else). A secret was issued, so
    /// it is audited in the same transaction as a `daftar_mfa` row with `tahap: "mulai"`
    /// (the confirmation writes `tahap: "konfirmasi"`; no CHECK change is needed).
    ///
    /// The start time is the caller's clock, not `now()`, so `konfirmasi` compares two readings of
    /// the same clock.
    pub async fn daftar(
        &self,
        k: &Konteks,
        sekarang: DateTime<Utc>,
    ) -> Result<Pendaftaran, GalatMfa> {
        let pengguna_id = k.pengguna_id;
        let mut raw = [0u8; 20];
        getrandom::fill(&mut raw).map_err(|_| GalatMfa::AcakGagal)?;
        let base32 = totp::encode(&raw);

        let amplop = self
            .brankas
            .enkripsi(&pengguna_id.to_string(), &NilaiAman::baru(base32.clone()))?;

        let mut tx = self.pool.begin().await?;
        let r = sqlx::query(
            "INSERT INTO pengguna_mfa \
             (pengguna_id, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, status, \
              didaftarkan_at) \
             VALUES ($1,$2,$3,$4,$5,'menunggu_konfirmasi',$6) \
             ON CONFLICT (pengguna_id) DO UPDATE SET \
               secret_ciphertext = EXCLUDED.secret_ciphertext, \
               secret_dek_terbungkus = EXCLUDED.secret_dek_terbungkus, \
               secret_nonce = EXCLUDED.secret_nonce, kek_id = EXCLUDED.kek_id, \
               status = 'menunggu_konfirmasi', dikonfirmasi_at = NULL, \
               didaftarkan_at = EXCLUDED.didaftarkan_at \
             WHERE pengguna_mfa.status = 'menunggu_konfirmasi'",
        )
        .bind(pengguna_id)
        .bind(&amplop.ciphertext)
        .bind(&amplop.dek_terbungkus)
        .bind(amplop.nonce)
        .bind(&amplop.kek_id)
        .bind(sekarang)
        .execute(&mut *tx)
        .await?;

        if r.rows_affected() == 0 {
            return Err(GalatMfa::KeadaanTidakCocok);
        }
        catat(&mut tx, k, Aksi::DaftarMfa, Hasil::Berhasil, Some("mulai")).await?;
        tx.commit().await?;
        Ok(Pendaftaran {
            pengguna_id,
            rahasia: NilaiAman::baru(base32),
            kedaluwarsa_at: sekarang + UMUR_PENDAFTARAN,
        })
    }

    /// Activate the pending secret with a TOTP code and mint 10 recovery codes, in one transaction:
    /// the old recovery codes are deleted, every other session of the user is deleted, the current
    /// session is stamped as MFA-verified, and the `daftar_mfa` audit row is written.
    ///
    /// Refused with [`GalatMfa::KeadaanTidakCocok`] when nothing is pending, and with
    /// [`GalatMfa::PendaftaranKedaluwarsa`] when the pending secret is older than
    /// [`UMUR_PENDAFTARAN`].
    pub async fn konfirmasi(
        &self,
        k: &Konteks,
        kode_totp: &str,
        sekarang: DateTime<Utc>,
    ) -> Result<KodePemulihan, GalatMfa> {
        let mut tx = self.pool.begin().await?;
        let b = baris_terkunci(&mut tx, k.pengguna_id).await?;
        if b.status != "menunggu_konfirmasi" {
            return Err(GalatMfa::KeadaanTidakCocok);
        }
        if sekarang > b.didaftarkan_at + UMUR_PENDAFTARAN {
            return Err(GalatMfa::PendaftaranKedaluwarsa);
        }
        let secret = self.buka_rahasia(k.pengguna_id, &b)?;
        let langkah = totp::cocok(&secret, kode_totp, sekarang).ok_or(GalatMfa::KodeTidakCocok)?;

        let r = sqlx::query(
            "UPDATE pengguna_mfa SET status='aktif', dikonfirmasi_at=$3, langkah_terakhir=$2 \
             WHERE pengguna_id=$1 AND status='menunggu_konfirmasi' AND langkah_terakhir < $2",
        )
        .bind(k.pengguna_id)
        .bind(langkah as i64)
        .bind(sekarang)
        .execute(&mut *tx)
        .await?;
        if r.rows_affected() != 1 {
            return Err(GalatMfa::KodeTidakCocok);
        }

        let kode = buat_kode_pemulihan(&mut tx, k.pengguna_id).await?;
        cabut_sesi_lain(&mut tx, k).await?;
        cap_sesi(&mut tx, k.sesi_id, Some(sekarang)).await?;
        catat(
            &mut tx,
            k,
            Aksi::DaftarMfa,
            Hasil::Berhasil,
            Some("konfirmasi"),
        )
        .await?;
        tx.commit().await?;
        metrik::perubahan(PerubahanMfa::DaftarMfa);
        Ok(kode)
    }

    /// Remove the user's own MFA after a proof (TOTP code or recovery code), in one transaction:
    /// the MFA row and recovery codes go, every other session is deleted, the stamp of the current
    /// session is cleared, and `nonaktifkan_mfa` is audited. Refused when TOTP is not active.
    pub async fn nonaktifkan(
        &self,
        k: &Konteks,
        bukti: Bukti<'_>,
        sekarang: DateTime<Utc>,
    ) -> Result<(), GalatMfa> {
        let mut tx = self.pool.begin().await?;
        let b = baris_terkunci(&mut tx, k.pengguna_id).await?;
        if b.status != "aktif" {
            return Err(GalatMfa::KeadaanTidakCocok);
        }
        let pakai_pemulihan = self.buktikan(&mut tx, k, &b, bukti, sekarang).await?;

        sqlx::query("DELETE FROM kode_pemulihan_mfa WHERE pengguna_id=$1")
            .bind(k.pengguna_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM pengguna_mfa WHERE pengguna_id=$1")
            .bind(k.pengguna_id)
            .execute(&mut *tx)
            .await?;
        cabut_sesi_lain(&mut tx, k).await?;
        cap_sesi(&mut tx, k.sesi_id, None).await?;
        catat(&mut tx, k, Aksi::NonaktifkanMfa, Hasil::Berhasil, None).await?;
        tx.commit().await?;
        if pakai_pemulihan {
            metrik::kode_pemulihan();
        }
        metrik::perubahan(PerubahanMfa::NonaktifkanMfa);
        Ok(())
    }

    /// Replace the recovery codes after a TOTP code: the old ones are deleted (used or not),
    /// 10 new ones are minted, and `ganti_kode_pemulihan` is audited. Sessions are untouched.
    pub async fn ganti_kode_pemulihan(
        &self,
        k: &Konteks,
        kode_totp: &str,
        sekarang: DateTime<Utc>,
    ) -> Result<KodePemulihan, GalatMfa> {
        let mut tx = self.pool.begin().await?;
        let b = baris_terkunci(&mut tx, k.pengguna_id).await?;
        if b.status != "aktif" {
            return Err(GalatMfa::KeadaanTidakCocok);
        }
        self.buktikan(&mut tx, k, &b, Bukti::Totp(kode_totp), sekarang)
            .await?;
        let kode = buat_kode_pemulihan(&mut tx, k.pengguna_id).await?;
        catat(&mut tx, k, Aksi::GantiKodePemulihan, Hasil::Berhasil, None).await?;
        tx.commit().await?;
        metrik::perubahan(PerubahanMfa::GantiKodePemulihan);
        Ok(kode)
    }

    /// Step-up: the user proves a code and the current session is stamped now. Audited as
    /// `verifikasi_mfa`; a refusal is recorded by [`Self::catat_ditolak`]. Refused when TOTP is
    /// not active.
    pub async fn verifikasi_sesi(
        &self,
        k: &Konteks,
        bukti: Bukti<'_>,
        sekarang: DateTime<Utc>,
    ) -> Result<(), GalatMfa> {
        let mut tx = self.pool.begin().await?;
        let b = baris_terkunci(&mut tx, k.pengguna_id).await?;
        if b.status != "aktif" {
            return Err(GalatMfa::KeadaanTidakCocok);
        }
        let pakai_pemulihan = self.buktikan(&mut tx, k, &b, bukti, sekarang).await?;
        cap_sesi(&mut tx, k.sesi_id, Some(sekarang)).await?;
        catat(&mut tx, k, Aksi::VerifikasiMfa, Hasil::Berhasil, None).await?;
        tx.commit().await?;
        if pakai_pemulihan {
            metrik::kode_pemulihan();
        }
        Ok(())
    }

    /// Record a refused self-service call (wrong password or code) as a `ditolak` row. Its own
    /// transaction: there is no effect to commit with it, and the row must outlive the 403.
    pub async fn catat_ditolak(&self, k: &Konteks, aksi: Aksi) -> Result<(), GalatMfa> {
        let mut tx = self.pool.begin().await?;
        catat(&mut tx, k, aksi, Hasil::Ditolak, None).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Check one proof inside the caller's transaction. A TOTP code advances the anti-replay step
    /// (shared by login, step-up and disable); a recovery code is consumed and audited. Returns
    /// whether a recovery code was used.
    async fn buktikan(
        &self,
        tx: &mut Transaction<'static, Postgres>,
        k: &Konteks,
        b: &BarisMfa,
        bukti: Bukti<'_>,
        sekarang: DateTime<Utc>,
    ) -> Result<bool, GalatMfa> {
        match bukti {
            Bukti::Totp(kode) => {
                let secret = self.buka_rahasia(k.pengguna_id, b)?;
                let langkah =
                    totp::cocok(&secret, kode.trim(), sekarang).ok_or(GalatMfa::KodeTidakCocok)?;
                langkah_naik(tx, k.pengguna_id, langkah).await?;
                Ok(false)
            }
            Bukti::Pemulihan(kode) => {
                pakai_pemulihan_dalam(
                    tx,
                    k.pengguna_id,
                    kode.trim(),
                    &k.sumber_ip,
                    &k.sesi_id.to_string(),
                    sekarang,
                )
                .await?;
                Ok(true)
            }
        }
    }

    /// Verify a TOTP code and advance the anti-replay step atomically (AC-5).
    pub async fn verifikasi(
        &self,
        pengguna_id: Uuid,
        kode: &str,
        sekarang: DateTime<Utc>,
    ) -> HasilVerifikasi {
        match self.verifikasi_dalam(pengguna_id, kode, sekarang).await {
            Ok(langkah) => HasilVerifikasi::Terima { langkah },
            Err(e) => HasilVerifikasi::Tolak(e),
        }
    }

    async fn verifikasi_dalam(
        &self,
        pengguna_id: Uuid,
        kode: &str,
        sekarang: DateTime<Utc>,
    ) -> Result<u64, GalatMfa> {
        let mut tx = self.pool.begin().await?;
        let b = baris_terkunci(&mut tx, pengguna_id).await?;
        if b.status != "aktif" {
            return Err(GalatMfa::KeadaanTidakCocok);
        }
        let secret = self.buka_rahasia(pengguna_id, &b)?;
        let langkah = totp::cocok(&secret, kode, sekarang).ok_or(GalatMfa::KodeTidakCocok)?;
        // Only one of N parallel callers can move the counter past this step.
        langkah_naik(&mut tx, pengguna_id, langkah).await?;
        tx.commit().await?;
        Ok(langkah)
    }

    /// Consume one recovery code, write the AC-7 audit row, bump the counter.
    pub async fn pakai_kode_pemulihan(
        &self,
        pengguna_id: Uuid,
        kode: &str,
        sumber_ip: &str,
        sesi_id: &str,
        sekarang: DateTime<Utc>,
    ) -> HasilPemulihan {
        match self
            .pakai_dalam(pengguna_id, kode, sumber_ip, sesi_id, sekarang)
            .await
        {
            Ok(sisa) => HasilPemulihan::Terima {
                sisa_kode_pemulihan: sisa,
            },
            Err(e) => HasilPemulihan::Tolak(e),
        }
    }

    async fn pakai_dalam(
        &self,
        pengguna_id: Uuid,
        kode: &str,
        sumber_ip: &str,
        sesi_id: &str,
        sekarang: DateTime<Utc>,
    ) -> Result<i64, GalatMfa> {
        let mut tx = self.pool.begin().await?;
        let sisa =
            pakai_pemulihan_dalam(&mut tx, pengguna_id, kode, sumber_ip, sesi_id, sekarang).await?;
        tx.commit().await?;
        metrik::kode_pemulihan();
        Ok(sisa)
    }

    fn buka_rahasia(&self, pengguna_id: Uuid, b: &BarisMfa) -> Result<String, GalatMfa> {
        // The column is bytea; AES-GCM nonces are 12 bytes.
        let nonce = b
            .secret_nonce
            .as_slice()
            .try_into()
            .map_err(|_| GalatMfa::DataRusak)?;
        let amplop = crate::secret::Amplop {
            nama: pengguna_id.to_string(),
            ciphertext: b.secret_ciphertext.clone(),
            dek_terbungkus: b.secret_dek_terbungkus.clone(),
            nonce,
            kek_id: b.kek_id.clone(),
        };
        Ok(self.brankas.dekripsi(&amplop)?.ke_dalam())
    }

    /// Whether the user has an active TOTP enrollment. Used at login to decide
    /// whether the code step follows the password (AC-9).
    pub async fn aktif(&self, pengguna_id: Uuid) -> Result<bool, GalatMfa> {
        Ok(self.keadaan(pengguna_id).await?.aktif)
    }

    /// Active or not, and since when (`GET /auth/me`).
    pub async fn keadaan(&self, pengguna_id: Uuid) -> Result<KeadaanMfa, GalatMfa> {
        let baris: Option<(bool, Option<DateTime<Utc>>)> = sqlx::query_as(
            "SELECT status = 'aktif', dikonfirmasi_at FROM pengguna_mfa WHERE pengguna_id = $1",
        )
        .bind(pengguna_id)
        .fetch_optional(&self.pool)
        .await?;
        let (aktif, dikonfirmasi_at) = baris.unwrap_or((false, None));
        Ok(KeadaanMfa {
            aktif,
            dikonfirmasi_at,
        })
    }

    /// Remaining unused recovery codes; `GET /auth/me` reports it (AC-14).
    pub async fn sisa_kode_pemulihan(&self, pengguna_id: Uuid) -> Result<i64, GalatMfa> {
        let sisa: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM kode_pemulihan_mfa WHERE pengguna_id = $1 AND dipakai_at IS NULL",
        )
        .bind(pengguna_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(sisa)
    }
}

#[derive(sqlx::FromRow)]
struct BarisMfa {
    status: String,
    #[allow(dead_code)]
    langkah_terakhir: i64,
    secret_ciphertext: Vec<u8>,
    secret_dek_terbungkus: Vec<u8>,
    secret_nonce: Vec<u8>,
    kek_id: String,
    didaftarkan_at: DateTime<Utc>,
}

/// The MFA row of `pengguna_id`, locked until the transaction ends so two calls on the same user
/// (confirm twice, disable while a step-up runs) serialize and the second sees the first's result.
/// No row is [`GalatMfa::KeadaanTidakCocok`]: for a self-service call "nothing pending" and "nothing
/// active" are the same answer.
async fn baris_terkunci(
    tx: &mut Transaction<'static, Postgres>,
    pengguna_id: Uuid,
) -> Result<BarisMfa, GalatMfa> {
    sqlx::query_as::<_, BarisMfa>(
        "SELECT status, langkah_terakhir, secret_ciphertext, secret_dek_terbungkus, \
                secret_nonce, kek_id, didaftarkan_at \
         FROM pengguna_mfa WHERE pengguna_id=$1 FOR UPDATE",
    )
    .bind(pengguna_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(GalatMfa::KeadaanTidakCocok)
}

/// Move the replay counter past `langkah`; a step that is not newer is a replay.
async fn langkah_naik(
    tx: &mut Transaction<'static, Postgres>,
    pengguna_id: Uuid,
    langkah: u64,
) -> Result<(), GalatMfa> {
    let r = sqlx::query(
        "UPDATE pengguna_mfa SET langkah_terakhir=$2 \
         WHERE pengguna_id=$1 AND status='aktif' AND langkah_terakhir < $2",
    )
    .bind(pengguna_id)
    .bind(langkah as i64)
    .execute(&mut **tx)
    .await?;
    if r.rows_affected() != 1 {
        return Err(GalatMfa::KodeTidakCocok);
    }
    Ok(())
}

/// Delete the old recovery codes (used or not) and mint [`JUMLAH_KODE_PEMULIHAN`] new ones. The
/// plaintext is returned to the caller once; only argon2id hashes are stored.
async fn buat_kode_pemulihan(
    tx: &mut Transaction<'static, Postgres>,
    pengguna_id: Uuid,
) -> Result<KodePemulihan, GalatMfa> {
    sqlx::query("DELETE FROM kode_pemulihan_mfa WHERE pengguna_id=$1")
        .bind(pengguna_id)
        .execute(&mut **tx)
        .await?;
    // Ten argon2id hashes: made on a blocking thread, then inserted.
    let dibuat = tokio::task::spawn_blocking(|| -> Result<Vec<(String, String)>, GalatMfa> {
        let mut hasil = Vec::with_capacity(JUMLAH_KODE_PEMULIHAN);
        for _ in 0..JUMLAH_KODE_PEMULIHAN {
            let mut raw = [0u8; 7];
            getrandom::fill(&mut raw).map_err(|_| GalatMfa::AcakGagal)?;
            let teks = totp::encode(&raw)[..PANJANG_KODE_PEMULIHAN].to_string();
            let hash = Argon2::default()
                .hash_password(teks.as_bytes())
                .map_err(|_| GalatMfa::DataRusak)?
                .to_string();
            hasil.push((teks, hash));
        }
        Ok(hasil)
    })
    .await
    .map_err(|_| GalatMfa::DataRusak)??;
    let mut kode = Vec::with_capacity(JUMLAH_KODE_PEMULIHAN);
    for (teks, hash) in dibuat {
        sqlx::query(
            "INSERT INTO kode_pemulihan_mfa (kode_id, pengguna_id, kode_hash) VALUES ($1,$2,$3)",
        )
        .bind(Uuid::now_v7())
        .bind(pengguna_id)
        .bind(&hash)
        .execute(&mut **tx)
        .await?;
        kode.push(teks);
    }
    Ok(KodePemulihan { kode })
}

/// Delete every session of the user except the one the request came in on. The current session
/// stays so its 8 hour absolute limit is not reset by a new one.
async fn cabut_sesi_lain(
    tx: &mut Transaction<'static, Postgres>,
    k: &Konteks,
) -> Result<(), GalatMfa> {
    sqlx::query("DELETE FROM admin_session WHERE pengguna_id=$1 AND sesi_id <> $2")
        .bind(k.pengguna_id)
        .bind(k.sesi_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Set (or clear) the MFA stamp of one session.
async fn cap_sesi(
    tx: &mut Transaction<'static, Postgres>,
    sesi_id: Uuid,
    cap: Option<DateTime<Utc>>,
) -> Result<(), GalatMfa> {
    sqlx::query("UPDATE admin_session SET mfa_terverifikasi_at=$2 WHERE sesi_id=$1")
        .bind(sesi_id)
        .bind(cap)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// One `audit_akses` row for a self-service MFA action. `chk_audit_target_pengguna` wants a target
/// for every action here except `verifikasi_mfa`; it is the actor.
async fn catat(
    tx: &mut Transaction<'static, Postgres>,
    k: &Konteks,
    aksi: Aksi,
    hasil: Hasil,
    tahap: Option<&str>,
) -> Result<(), GalatMfa> {
    let mut baris = AksesBaru::berhasil(Pelaku::baru(k.pengguna_id, k.peran), aksi)
        .dengan_sumber_ip(k.sumber_ip.clone())
        .dengan_sesi(k.sesi_id.to_string());
    if aksi != Aksi::VerifikasiMfa {
        baris = baris.dengan_target_pengguna(k.pengguna_id);
    }
    if let Some(tahap) = tahap {
        baris = baris.dengan_filter(serde_json::json!({ "tahap": tahap }));
    }
    baris.hasil = hasil;
    Penulis::baru(tx).catat_akses(baris).await?;
    Ok(())
}

/// Consume one recovery code on the caller's transaction and write the AC-7 audit row. Returns the
/// number of codes left.
async fn pakai_pemulihan_dalam(
    tx: &mut Transaction<'static, Postgres>,
    pengguna_id: Uuid,
    kode: &str,
    sumber_ip: &str,
    sesi_id: &str,
    sekarang: DateTime<Utc>,
) -> Result<i64, GalatMfa> {
    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM pengguna_mfa WHERE pengguna_id=$1")
            .bind(pengguna_id)
            .fetch_optional(&mut **tx)
            .await?;
    if status.as_deref() != Some("aktif") {
        return Err(GalatMfa::KeadaanTidakCocok);
    }

    let baris: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT kode_id, kode_hash FROM kode_pemulihan_mfa \
         WHERE pengguna_id=$1 AND dipakai_at IS NULL",
    )
    .bind(pengguna_id)
    .fetch_all(&mut **tx)
    .await?;
    // argon2id is deliberately slow (up to 10 hashes here) and the user's MFA row stays locked
    // meanwhile, so the work runs on a blocking thread, not on an async worker. It cannot be moved
    // outside the lock: the hashes belong to the rows this transaction is about to update.
    let teks = kode.to_owned();
    let kode_id = tokio::task::spawn_blocking(move || {
        baris
            .iter()
            .find(|(_, hash)| verifikasi_password(&teks, hash))
            .map(|(id, _)| *id)
    })
    .await
    .map_err(|_| GalatMfa::DataRusak)?
    .ok_or(GalatMfa::KodeTidakCocok)?;

    // The trigger allows NULL → not-NULL only once; a second winner gets 0 rows.
    let r = sqlx::query(
        "UPDATE kode_pemulihan_mfa SET dipakai_at=$2 \
         WHERE kode_id=$1 AND dipakai_at IS NULL",
    )
    .bind(kode_id)
    .bind(sekarang)
    .execute(&mut **tx)
    .await?;
    if r.rows_affected() != 1 {
        return Err(GalatMfa::KodeSudahDipakai);
    }

    let peran = peran_pengguna(tx, pengguna_id).await?;
    let mut penulis = Penulis::baru(tx);
    let mut baris_audit =
        AksesBaru::berhasil(Pelaku::baru(pengguna_id, peran), Aksi::PakaiKodePemulihan);
    baris_audit.sumber_ip = Some(sumber_ip.to_string());
    baris_audit.sesi_id = Some(sesi_id.to_string());
    baris_audit.filter_kueri = Some(serde_json::json!({ "kode_id": kode_id.to_string() }));
    penulis.catat_akses(baris_audit).await?;

    let sisa: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM kode_pemulihan_mfa \
         WHERE pengguna_id=$1 AND dipakai_at IS NULL",
    )
    .bind(pengguna_id)
    .fetch_one(&mut **tx)
    .await?;
    Ok(sisa)
}

async fn peran_pengguna(
    tx: &mut Transaction<'static, Postgres>,
    pengguna_id: Uuid,
) -> Result<Peran, GalatMfa> {
    let peran = sqlx::query_scalar::<_, String>(
        "SELECT peran FROM admin_user_peran \
         WHERE pengguna_id=$1 AND dicabut_at IS NULL \
         ORDER BY CASE peran WHEN 'platform_admin' THEN 0 WHEN 'auditor' THEN 1 ELSE 2 END \
         LIMIT 1",
    )
    .bind(pengguna_id)
    .fetch_optional(&mut **tx)
    .await?;
    match peran.as_deref() {
        Some("platform_admin") => Ok(Peran::PlatformAdmin),
        Some("auditor") => Ok(Peran::Auditor),
        Some("operator") => Ok(Peran::Operator),
        Some("client_owner") => Ok(Peran::ClientOwner),
        _ => Err(GalatMfa::DataRusak),
    }
}

/// Delete the MFA row (active or pending) and the recovery codes of `pengguna_id` on the caller's
/// transaction (`mfa reset`, CLI). Returns whether an MFA row existed. The caller deletes the sessions
/// and writes the audit row in the same transaction.
pub async fn hapus_mfa_dalam(
    tx: &mut Transaction<'static, Postgres>,
    pengguna_id: Uuid,
) -> Result<bool, GalatMfa> {
    sqlx::query("DELETE FROM kode_pemulihan_mfa WHERE pengguna_id=$1")
        .bind(pengguna_id)
        .execute(&mut **tx)
        .await?;
    let r = sqlx::query("DELETE FROM pengguna_mfa WHERE pengguna_id=$1")
        .bind(pengguna_id)
        .execute(&mut **tx)
        .await?;
    Ok(r.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_bukti_tidak_menampilkan_kode() {
        for b in [Bukti::Totp("123456"), Bukti::Pemulihan("ABCD-EFGH-1234")] {
            let teks = format!("{b:?}");
            assert!(
                teks.starts_with("Bukti::") && teks.ends_with("(***)"),
                "{teks}"
            );
            assert!(!teks.contains("123456") && !teks.contains("ABCD"), "{teks}");
        }
    }

    #[test]
    fn pengguna_id_menjadi_aad() {
        // AAD = nama amplop; a ciphertext sealed for A must not open as B (AC-6).
        let brankas = crate::secret::Brankas::dari_isi_kek(&"5a".repeat(32)).unwrap();
        let a = brankas
            .enkripsi(
                "aaaaaaaa-0000-0000-0000-000000000000",
                &NilaiAman::baru("rahasia".into()),
            )
            .unwrap();
        let mut salah = a.clone();
        salah.nama = "bbbbbbbb-0000-0000-0000-000000000000".into();
        assert!(brankas.dekripsi(&salah).is_err());
        assert!(brankas.dekripsi(&a).is_ok());
    }

    #[test]
    fn label_metrik_perubahan_adalah_himpunan_tertutup_dan_sama_dengan_aksi_audit() {
        let label: Vec<&str> = PerubahanMfa::SEMUA
            .iter()
            .map(|p| p.aksi().as_str())
            .collect();
        assert_eq!(
            label,
            [
                "daftar_mfa",
                "nonaktifkan_mfa",
                "ganti_kode_pemulihan",
                "reset_mfa"
            ]
        );
    }
}
