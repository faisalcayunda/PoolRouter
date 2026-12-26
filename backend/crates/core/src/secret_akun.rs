//! Provider secrets as one account sees them (ADR-0014 D2).
//!
//! An account is an upstream pool. A provider secret is global (`provider_secret`) unless the account overrides it
//! (`upstream_pool_secret`); the override wins, name by name. This is the one place that reads both tables, so the worker and the
//! webserver cannot resolve a name differently.
//!
//! The override envelope is sealed with the AAD [`aad_upstream_pool`], so it opens only for the account it was written for. A
//! row copied to another account, or to the global name, does not open, and nothing falls back to the global value: an override
//! that fails to open is an error, never a silent switch to another key.
//!
//! No value, and no part of one, reaches an error message. [`GalatSecretAkun`] names the secret and the upstream pool only.

use std::collections::BTreeMap;
use std::fmt;

use sqlx::{PgPool, Row};
use uuid::Uuid;

pub use crate::secret::aad_upstream_pool;
use crate::secret::{Amplop, Brankas};

/// Override rows of one account first, then global rows; `DISTINCT ON (nama)` keeps the override when both exist. The
/// `ditimpa` flag says which AAD the envelope was sealed with.
const SQL_SECRET_AKUN: &str = "\
SELECT DISTINCT ON (nama) nama, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, ditimpa
  FROM (SELECT nama_secret AS nama, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, true AS ditimpa
          FROM upstream_pool_secret
         WHERE upstream_pool_id = $1 AND nama_secret = ANY($2)
        UNION ALL
        SELECT nama_secret, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, false
          FROM provider_secret
         WHERE nama_secret = ANY($2)) s
 ORDER BY nama, ditimpa DESC";

/// Why a secret could not be resolved for an account. `Display` carries the names, never a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GalatSecretAkun {
    /// The query failed, or a row did not have the shape the table promises.
    Db(String),
    /// No override and no global row has this name.
    Hilang {
        nama: String,
        upstream_pool_id: Uuid,
    },
    /// The envelope did not open. `ditimpa` is true when it was the account's own override.
    TidakTerbuka {
        nama: String,
        upstream_pool_id: Uuid,
        ditimpa: bool,
    },
}

impl fmt::Display for GalatSecretAkun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Db(pesan) => write!(f, "secret: pembacaan gagal: {pesan}"),
            Self::Hilang {
                nama,
                upstream_pool_id,
            } => write!(
                f,
                "secret {nama} tidak ada (upstream pool {upstream_pool_id})"
            ),
            Self::TidakTerbuka {
                nama,
                upstream_pool_id,
                ditimpa,
            } => write!(
                f,
                "secret {nama} tidak dapat dibuka (upstream pool {upstream_pool_id}, {})",
                if *ditimpa { "override akun" } else { "global" }
            ),
        }
    }
}

impl std::error::Error for GalatSecretAkun {}

/// Opens the secrets `nama` for one account: its override when it has one, else the global value. The map is keyed by the plain
/// name, so templates and the response mask need not know which table a value came from. An empty `nama` reads nothing.
pub async fn buka_secret_akun(
    db: &PgPool,
    brankas: &Brankas,
    upstream_pool_id: Uuid,
    nama: &[String],
) -> Result<BTreeMap<String, String>, GalatSecretAkun> {
    let mut peta = BTreeMap::new();
    if nama.is_empty() {
        return Ok(peta);
    }
    let baris = sqlx::query(SQL_SECRET_AKUN)
        .bind(upstream_pool_id)
        .bind(nama)
        .fetch_all(db)
        .await
        .map_err(|e| GalatSecretAkun::Db(e.to_string()))?;
    for b in &baris {
        let kolom_rusak = |kolom: &str| GalatSecretAkun::Db(format!("kolom {kolom} tidak terbaca"));
        let nama_baris: String = b.try_get("nama").map_err(|_| kolom_rusak("nama"))?;
        let ditimpa: bool = b.try_get("ditimpa").map_err(|_| kolom_rusak("ditimpa"))?;
        let nonce: Vec<u8> = b
            .try_get("secret_nonce")
            .map_err(|_| kolom_rusak("secret_nonce"))?;
        let amplop = Amplop {
            nama: if ditimpa {
                aad_upstream_pool(upstream_pool_id, &nama_baris)
            } else {
                nama_baris.clone()
            },
            ciphertext: b
                .try_get("secret_ciphertext")
                .map_err(|_| kolom_rusak("secret_ciphertext"))?,
            dek_terbungkus: b
                .try_get("secret_dek_terbungkus")
                .map_err(|_| kolom_rusak("secret_dek_terbungkus"))?,
            nonce: <[u8; 12]>::try_from(nonce.as_slice())
                .map_err(|_| GalatSecretAkun::Db("secret_nonce bukan 12 byte".to_owned()))?,
            kek_id: b.try_get("kek_id").map_err(|_| kolom_rusak("kek_id"))?,
        };
        let nilai = brankas
            .dekripsi(&amplop)
            .map_err(|_| GalatSecretAkun::TidakTerbuka {
                nama: nama_baris.clone(),
                upstream_pool_id,
                ditimpa,
            })?;
        peta.insert(nama_baris, nilai.ke_dalam());
    }
    if let Some(hilang) = nama.iter().find(|n| !peta.contains_key(*n)) {
        return Err(GalatSecretAkun::Hilang {
            nama: hilang.clone(),
            upstream_pool_id,
        });
    }
    Ok(peta)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pesan_galat_menyebut_nama_dan_pool_tanpa_nilai() {
        let pool = Uuid::from_u128(7);
        let galat = GalatSecretAkun::TidakTerbuka {
            nama: "KUNCI".to_owned(),
            upstream_pool_id: pool,
            ditimpa: true,
        };
        let teks = galat.to_string();
        assert!(
            teks.contains("KUNCI") && teks.contains(&pool.to_string()),
            "{teks}"
        );
        let hilang = GalatSecretAkun::Hilang {
            nama: "KUNCI".to_owned(),
            upstream_pool_id: pool,
        }
        .to_string();
        assert!(
            hilang.contains("KUNCI") && hilang.contains(&pool.to_string()),
            "{hilang}"
        );
    }
}
