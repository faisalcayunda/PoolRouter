//! The keyed, versioned pseudonym of a NIK (ADR-0001 section 7.1, ADR-0006 section 8, contract 8.2).
//!
//! One function, [`nik_hmac`], is the only way a NIK becomes a pseudonym: the audit rows, the archive job and the
//! restore requests all call it, so a search in the archive finds exactly what the job wrote. The digest is
//! `HMAC-SHA256(key of the version, NIK)` in lowercase hex. Before BE-4 the admin API hashed the NIK with a bare
//! SHA-256; a 16-digit NIK has few enough values to brute-force an unkeyed digest, so that was a security finding and
//! the rows it left behind are marked by `kunci_hmac_versi IS NULL`.
//!
//! The key comes from `POOLROUTER_NIK_HMAC_KEY` and is version 1 ([`VersiKunciHmac::F1`]). A rotation adds a version
//! to [`KunciNikHmac`]; objects and restore requests already carry the version they were hashed with, so an old
//! archive is still searchable with its own key.

use std::fmt;

use aws_lc_rs::hmac;
use sqlx::PgPool;

use crate::admin::aman::Nik;
use crate::arsip::VersiKunciHmac;
use crate::audit::NikHmac;

/// Shortest key accepted, in bytes. HMAC-SHA256 gains nothing from a longer key past its block size, but a key
/// shorter than the digest is a configuration mistake worth refusing at start.
pub const PANJANG_KUNCI_MIN: usize = 32;

/// What the key fingerprint is a MAC of. Fixed, and not a prefix of any message [`nik_hmac`] or [`nik_hmac_tanpa_nik`]
/// signs.
const LABEL_SIDIK: &[u8] = b"poolrouter-nik-hmac-kunci-sidik-v1";

/// Why a pseudonym could not be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GalatNikHmac {
    /// The key is empty or shorter than [`PANJANG_KUNCI_MIN`].
    KunciTerlaluPendek,
    /// No key is held for this version.
    VersiTidakAda(i32),
}

impl fmt::Display for GalatNikHmac {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::KunciTerlaluPendek => write!(
                f,
                "kunci HMAC NIK harus berisi paling sedikit {PANJANG_KUNCI_MIN} byte"
            ),
            Self::VersiTidakAda(v) => write!(f, "tidak ada kunci HMAC NIK untuk versi {v}"),
        }
    }
}

impl std::error::Error for GalatNikHmac {}

/// The HMAC keys by version. `Debug` prints the versions only.
pub struct KunciNikHmac {
    kunci: Vec<(VersiKunciHmac, hmac::Key)>,
    aktif: VersiKunciHmac,
}

impl KunciNikHmac {
    /// The key of `POOLROUTER_NIK_HMAC_KEY`, as version 1. The value is used as its UTF-8 bytes, the way the
    /// operator wrote it (hex, base64 or a passphrase all work; they only differ in strength).
    pub fn dari_secret(isi: &str) -> Result<Self, GalatNikHmac> {
        Self::dari_bytes(VersiKunciHmac::F1, isi.as_bytes())
    }

    /// One key at an explicit version.
    pub fn dari_bytes(versi: VersiKunciHmac, bahan: &[u8]) -> Result<Self, GalatNikHmac> {
        if bahan.len() < PANJANG_KUNCI_MIN {
            return Err(GalatNikHmac::KunciTerlaluPendek);
        }
        Ok(Self {
            kunci: vec![(versi, hmac::Key::new(hmac::HMAC_SHA256, bahan))],
            aktif: versi,
        })
    }

    /// The version new pseudonyms (audit rows, archive objects) are made with.
    pub const fn versi_aktif(&self) -> VersiKunciHmac {
        self.aktif
    }

    /// Every version this process can compute, oldest first. Restore requests hold one pseudonym per version found in
    /// the manifests of their range.
    pub fn versi(&self) -> impl Iterator<Item = VersiKunciHmac> + '_ {
        self.kunci.iter().map(|(v, _)| *v)
    }

    /// The fingerprint of one version: `HMAC-SHA256(key of the version, a fixed label)` in lowercase hex. It is a MAC of a
    /// constant, so it names the key without being a pseudonym of any NIK, and it differs for any other key.
    pub fn sidik(&self, versi: VersiKunciHmac) -> Result<String, GalatNikHmac> {
        Ok(hitung(self.untuk(versi)?, LABEL_SIDIK)?.as_str().to_owned())
    }

    fn untuk(&self, versi: VersiKunciHmac) -> Result<&hmac::Key, GalatNikHmac> {
        self.kunci
            .iter()
            .find(|(v, _)| *v == versi)
            .map(|(_, k)| k)
            .ok_or(GalatNikHmac::VersiTidakAda(versi.nilai()))
    }
}

impl fmt::Debug for KunciNikHmac {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KunciNikHmac")
            .field(
                "versi",
                &self
                    .kunci
                    .iter()
                    .map(|(v, _)| v.nilai())
                    .collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

/// `HMAC-SHA256(key of versi, nik)` in lowercase hex. The NIK is the 16 digits as written, nothing else.
pub fn nik_hmac(
    kunci: &KunciNikHmac,
    versi: VersiKunciHmac,
    nik: &Nik,
) -> Result<NikHmac, GalatNikHmac> {
    hitung(kunci.untuk(versi)?, nik.utuh().expose().as_bytes())
}

/// The pseudonym of a row that has no NIK, so the archive column `nik_hmac` is never empty. It is keyed and bound to
/// the row (`tanpa-nik:<kode_transaksi>`), so it equals the pseudonym of no real NIK and of no other row.
pub fn nik_hmac_tanpa_nik(
    kunci: &KunciNikHmac,
    versi: VersiKunciHmac,
    kode_transaksi: &str,
) -> Result<NikHmac, GalatNikHmac> {
    hitung(
        kunci.untuk(versi)?,
        format!("tanpa-nik:{kode_transaksi}").as_bytes(),
    )
}

fn hitung(kunci: &hmac::Key, pesan: &[u8]) -> Result<NikHmac, GalatNikHmac> {
    let tag = hmac::sign(kunci, pesan);
    let mut hex = String::with_capacity(64);
    for b in tag.as_ref() {
        hex.push_str(&format!("{b:02x}"));
    }
    // 32 bytes always give 64 lowercase hex characters, which is what `NikHmac::parse` accepts.
    NikHmac::parse(hex).map_err(|_| GalatNikHmac::KunciTerlaluPendek)
}

/// Why [`pastikan_sidik`] refused.
#[derive(Debug)]
pub enum GalatSidik {
    /// The database could not be asked.
    Basis(sqlx::Error),
    /// The fingerprint stored for this version is not the one of the key this process holds.
    Beda(i32),
    /// The key could not make its own fingerprint.
    Kunci(GalatNikHmac),
}

impl fmt::Display for GalatSidik {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Basis(e) => write!(f, "database: {e}"),
            Self::Beda(v) => write!(
                f,
                "POOLROUTER_NIK_HMAC_KEY versi {v} bukan kunci yang pernah dipakai di basis data ini (sidik tidak sama); \
                 NIK yang di-hash dengannya tidak akan cocok dengan arsip dan audit yang ada"
            ),
            Self::Kunci(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for GalatSidik {}

/// Start-up check of the NIK key (S5): registers the fingerprint of every version this process holds the first time it
/// is seen (`fn_nik_hmac_sidik_cocok`) and compares it on every start after that. A process with another key refuses to
/// run: its pseudonyms would match nothing written before, and what it writes nothing could find later. The pool role needs
/// EXECUTE on the function (`pr_admin_api` for the webserver, `pr_job_arsip` for the archive job).
pub async fn pastikan_sidik(pool: &PgPool, kunci: &KunciNikHmac) -> Result<(), GalatSidik> {
    for versi in kunci.versi() {
        let sidik = kunci.sidik(versi).map_err(GalatSidik::Kunci)?;
        let cocok: bool = sqlx::query_scalar("SELECT fn_nik_hmac_sidik_cocok($1, $2)")
            .bind(versi.nilai())
            .bind(&sidik)
            .fetch_one(pool)
            .await
            .map_err(GalatSidik::Basis)?;
        if !cocok {
            return Err(GalatSidik::Beda(versi.nilai()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kunci() -> KunciNikHmac {
        KunciNikHmac::dari_secret("kunci-uji-nik-hmac-dengan-panjang-cukup-0123").unwrap()
    }

    fn nik(s: &str) -> Nik {
        Nik::parse(s).unwrap()
    }

    #[test]
    fn deterministik_dan_berkunci() {
        let a = nik_hmac(&kunci(), VersiKunciHmac::F1, &nik("0000000000000001")).unwrap();
        let b = nik_hmac(&kunci(), VersiKunciHmac::F1, &nik("0000000000000001")).unwrap();
        assert_eq!(a, b);
        let lain =
            KunciNikHmac::dari_secret("kunci-lain-yang-juga-cukup-panjang-9876543210").unwrap();
        let c = nik_hmac(&lain, VersiKunciHmac::F1, &nik("0000000000000001")).unwrap();
        assert_ne!(a, c, "kunci lain, intisari lain");
        // not the bare SHA-256 of the NIK, which was the finding
        use sha2::Digest as _;
        let polos: String = sha2::Sha256::digest(b"0000000000000001")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_ne!(a.as_str(), polos, "intisari tanpa kunci tidak boleh sama");
    }

    #[test]
    fn vektor_jawaban_diketahui() {
        // Reference values from Python `hmac.new(key, msg, sha256).hexdigest()`, an independent implementation.
        let k = KunciNikHmac::dari_bytes(VersiKunciHmac::F1, &[0x0b; 32]).unwrap();
        let h = nik_hmac(&k, VersiKunciHmac::F1, &nik("0000000000000001")).unwrap();
        assert_eq!(
            h.as_str(),
            "b86fa17a5fae594a37f8a17abf1fd51fd9ae3a410e3505ca753a37789b3f254a"
        );
        let k = KunciNikHmac::dari_bytes(VersiKunciHmac::F1, &[b'k'; 32]).unwrap();
        let t = nik_hmac_tanpa_nik(&k, VersiKunciHmac::F1, "abc").unwrap();
        assert_eq!(
            t.as_str(),
            "6d9e61ae37ef90fa0888b25733b6984b2e128ef35a4c7ca7ef2f6c32a64ca1ee"
        );
    }

    #[test]
    fn versi_yang_tidak_dipegang_ditolak() {
        let v2 = VersiKunciHmac::baru(2).unwrap();
        assert_eq!(
            nik_hmac(&kunci(), v2, &nik("0000000000000001")).unwrap_err(),
            GalatNikHmac::VersiTidakAda(2)
        );
    }

    #[test]
    fn kunci_pendek_ditolak() {
        assert_eq!(
            KunciNikHmac::dari_secret("pendek").unwrap_err(),
            GalatNikHmac::KunciTerlaluPendek
        );
    }

    #[test]
    fn baris_tanpa_nik_mendapat_intisari_sendiri() {
        let a = nik_hmac_tanpa_nik(&kunci(), VersiKunciHmac::F1, "k1").unwrap();
        let b = nik_hmac_tanpa_nik(&kunci(), VersiKunciHmac::F1, "k2").unwrap();
        assert_ne!(a, b);
        let nik_asli = nik_hmac(&kunci(), VersiKunciHmac::F1, &nik("0000000000000001")).unwrap();
        assert_ne!(a, nik_asli);
    }

    #[test]
    fn sidik_menamai_kunci_tanpa_menjadi_pseudonim_nik() {
        let a = kunci();
        let b = KunciNikHmac::dari_secret("kunci-lain-dengan-panjang-yang-cukup-juga").unwrap();
        let sa = a.sidik(VersiKunciHmac::F1).unwrap();
        assert_eq!(sa.len(), 64);
        assert_eq!(sa, kunci().sidik(VersiKunciHmac::F1).unwrap());
        assert_ne!(sa, b.sidik(VersiKunciHmac::F1).unwrap());
        // not the pseudonym of a NIK or of a row without one
        let nik_asli = nik_hmac(&a, VersiKunciHmac::F1, &nik("0000000000000001")).unwrap();
        assert_ne!(sa, nik_asli.as_str());
        assert_ne!(
            sa,
            nik_hmac_tanpa_nik(&a, VersiKunciHmac::F1, "k1")
                .unwrap()
                .as_str()
        );
        assert!(!format!("{a:?}").contains(&sa));
    }

    #[test]
    fn debug_tidak_menampilkan_kunci() {
        let teks = format!("{:?}", kunci());
        assert!(!teks.contains("kunci-uji"));
        assert!(teks.contains("versi"));
    }
}
