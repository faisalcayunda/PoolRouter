//! The OIDC flow state in Redis: one record per started login, single use.
//!
//! `pr:oidc:<sha256(state)>` holds what the callback needs and nothing the browser can read: the
//! hash of the binding cookie, the nonce, the PKCE verifier, where to go back to, the flow mode
//! and (link mode) who asked. The state itself is only a key, hashed, so a Redis dump yields no
//! usable `state`. The verifier is never put in a cookie.
//!
//! [`NegaraOidc::ambil`] reads and deletes the record in one Lua call, and leaves a tombstone
//! (`pr:oidc:used:<hash>`) so the callback can tell a link that was already used from one that
//! expired. Both are the same closed outcome for the user (`/login?sso=...`), but they are
//! different events for the operator, and a replay is worth a log line.
//!
//! No type here derives `Debug`: the record carries a nonce and a verifier.

use std::time::Duration;

use aws_lc_rs::digest::{SHA256, digest};
use poolrouter_core::kredensial::base64url_encode;
use redis::Script;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// How long a started login may take (the record and the binding cookie).
pub const TTL_DETIK: u64 = 600;
/// The tombstone outlives the record, so a replay inside the link's lifetime is "used".
const TTL_BEKAS_DETIK: u64 = 900;
const BATAS_WAKTU: Duration = Duration::from_secs(1);
const PREFIKS: &str = "pr:oidc:";
const PREFIKS_BEKAS: &str = "pr:oidc:used:";

/// What the callback does with a verified identity.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Log the linked account in.
    Login,
    /// Link the identity to the account that asked (`pengguna_id`).
    Tautkan,
}

/// The record behind one `state`.
#[derive(Serialize, Deserialize)]
pub struct Catatan {
    /// Hex SHA-256 of the binding cookie value of the browser that started the flow.
    pub ikat: String,
    pub nonce: String,
    /// PKCE code verifier (RFC 7636), sent to the token endpoint and never to a browser.
    pub verifier: String,
    /// A same-origin path (see `kembali_sah`), where login mode ends up.
    pub kembali: String,
    pub mode: Mode,
    /// Link mode: the account that confirmed its password and asked to link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pengguna_id: Option<Uuid>,
    /// Link mode: the session of that request, for the audit row (an id, never the token).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sesi_id: Option<Uuid>,
    /// Link mode: the role that session acted under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peran: Option<String>,
}

pub enum Ambil {
    Ada(Box<Catatan>),
    /// The state was consumed before: a replay.
    Terpakai,
    /// Unknown or expired.
    TidakAda,
}

/// Redis failed, timed out, or held something unreadable. Carries nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PenyimpananGagal;

/// Read the record, delete it, and leave the tombstone, atomically. Answers `{1, value}`,
/// `{2, ''}` (used before) or `{0, ''}`.
const SKRIP_AMBIL: &str = r"
local v = redis.call('GET', KEYS[1])
if v then
  redis.call('DEL', KEYS[1])
  redis.call('SET', KEYS[2], '1', 'EX', ARGV[1])
  return {1, v}
end
if redis.call('EXISTS', KEYS[2]) == 1 then
  return {2, ''}
end
return {0, ''}
";

pub struct NegaraOidc {
    klien: redis::Client,
    ambil: Script,
}

/// Lowercase hex SHA-256: the key under which a `state` and a binding value are stored.
pub fn hash_hex(teks: &str) -> String {
    let d = digest(&SHA256, teks.as_bytes());
    d.as_ref()
        .iter()
        .fold(String::with_capacity(64), |mut s, b| {
            use std::fmt::Write as _;
            let _ = write!(s, "{b:02x}");
            s
        })
}

/// 256 random bits as base64url (43 characters): a state, a nonce, a PKCE verifier or a binding.
pub fn acak_b64() -> Result<String, PenyimpananGagal> {
    let mut mentah = [0u8; 32];
    aws_lc_rs::rand::fill(&mut mentah).map_err(|_| PenyimpananGagal)?;
    Ok(base64url_encode(&mentah))
}

/// The PKCE S256 challenge of a verifier (RFC 7636 section 4.2).
pub fn tantangan_s256(verifier: &str) -> String {
    base64url_encode(digest(&SHA256, verifier.as_bytes()).as_ref())
}

impl NegaraOidc {
    pub fn baru(klien: redis::Client) -> Self {
        Self {
            klien,
            ambil: Script::new(SKRIP_AMBIL),
        }
    }

    pub async fn simpan(&self, state: &str, catatan: &Catatan) -> Result<(), PenyimpananGagal> {
        let nilai = serde_json::to_string(catatan).map_err(|_| PenyimpananGagal)?;
        let kunci = format!("{PREFIKS}{}", hash_hex(state));
        let kerja = async {
            let mut conn = self.klien.get_multiplexed_async_connection().await?;
            let _: () = redis::cmd("SET")
                .arg(&kunci)
                .arg(&nilai)
                .arg("EX")
                .arg(TTL_DETIK)
                .query_async(&mut conn)
                .await?;
            Ok::<(), redis::RedisError>(())
        };
        selesai(tokio::time::timeout(BATAS_WAKTU, kerja).await)
    }

    /// Consume the record of `state` (single use).
    pub async fn ambil(&self, state: &str) -> Result<Ambil, PenyimpananGagal> {
        let hash = hash_hex(state);
        let kunci = format!("{PREFIKS}{hash}");
        let bekas = format!("{PREFIKS_BEKAS}{hash}");
        let kerja = async {
            let mut conn = self.klien.get_multiplexed_async_connection().await?;
            let hasil: (i64, String) = self
                .ambil
                .key(&kunci)
                .key(&bekas)
                .arg(TTL_BEKAS_DETIK)
                .invoke_async(&mut conn)
                .await?;
            Ok::<_, redis::RedisError>(hasil)
        };
        match selesai(tokio::time::timeout(BATAS_WAKTU, kerja).await)? {
            (1, nilai) => serde_json::from_str::<Catatan>(&nilai)
                .map(|c| Ambil::Ada(Box::new(c)))
                .map_err(|_| PenyimpananGagal),
            (2, _) => Ok(Ambil::Terpakai),
            _ => Ok(Ambil::TidakAda),
        }
    }
}

/// Log the kind of a Redis failure (never its text, which can carry addresses) and flatten it.
fn selesai<T>(
    hasil: Result<redis::RedisResult<T>, tokio::time::error::Elapsed>,
) -> Result<T, PenyimpananGagal> {
    match hasil {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => {
            tracing::error!(kind = ?e.kind(), "admin: negara OIDC: Redis gagal");
            Err(PenyimpananGagal)
        }
        Err(_) => {
            tracing::error!("admin: negara OIDC: Redis melewati batas waktu");
            Err(PenyimpananGagal)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_lowercase_hex_and_not_the_input() {
        let h = hash_hex("state-uji");
        assert_eq!(h.len(), 64);
        assert!(
            h.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        assert_ne!(h, "state-uji");
        assert_eq!(h, hash_hex("state-uji"));
    }

    #[test]
    fn random_values_are_256_bits_and_differ() {
        let a = acak_b64().unwrap();
        assert_eq!(a.len(), 43);
        assert_ne!(a, acak_b64().unwrap());
    }

    #[test]
    fn pkce_challenge_matches_the_rfc_7636_example() {
        // RFC 7636 appendix B.
        assert_eq!(
            tantangan_s256("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn record_round_trips_and_omits_empty_link_fields() {
        let c = Catatan {
            ikat: "ab".into(),
            nonce: "n".into(),
            verifier: "v".into(),
            kembali: "/clients".into(),
            mode: Mode::Login,
            pengguna_id: None,
            sesi_id: None,
            peran: None,
        };
        let teks = serde_json::to_string(&c).unwrap();
        assert!(teks.contains(r#""mode":"login""#) && !teks.contains("pengguna_id"));
        let balik: Catatan = serde_json::from_str(&teks).unwrap();
        assert!(balik.mode == Mode::Login && balik.kembali == "/clients");
    }
}
