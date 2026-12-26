//! Per-IP fixed-window limiter for the two public SSO navigations (`oidc/mulai`, `oidc/callback`).
//!
//! Those endpoints take no credentials, so the per-username login bucket cannot protect them. Each
//! request counts against the caller's address (the same `X-Real-IP` rule as `login`), and the
//! window is one minute. The count is an atomic Redis `INCR`, so parallel requests cannot all
//! slip under the limit. Redis unreachable is an error, never a pass: without Redis the SSO flow
//! has no state store either.

use std::time::Duration;

use redis::Script;

/// Requests per address per window, across both SSO navigations. A login takes two (start and
/// callback), so this is about thirty logins a minute from one address (an office NAT included).
pub const MAKS_PER_JENDELA: i64 = 60;
pub const JENDELA_MS: u64 = 60_000;
const PREFIKS: &str = "pr:oidc:ip:";
const BATAS_WAKTU: Duration = Duration::from_millis(500);

/// Count one request and answer the count and the milliseconds left in the window.
const SKRIP_HITUNG: &str = r"
local n = redis.call('INCR', KEYS[1])
if n == 1 or redis.call('PTTL', KEYS[1]) < 0 then
  redis.call('PEXPIRE', KEYS[1], ARGV[1])
end
return {n, redis.call('PTTL', KEYS[1])}
";

/// What the limiter decided for one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Putusan {
    Lolos,
    /// Over the limit; seconds until the window ends, at least 1.
    Ditolak {
        coba_lagi_detik: u64,
    },
}

/// Redis could not be reached or answered in time. Carries no detail: driver text can include
/// addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RedisTidakTersedia;

pub struct BatasIp {
    klien: redis::Client,
    hitung: Script,
}

impl BatasIp {
    pub fn baru(klien: redis::Client) -> Self {
        Self {
            klien,
            hitung: Script::new(SKRIP_HITUNG),
        }
    }

    /// Count this request for `ip` (an address already parsed by the caller, so it holds no
    /// separator that could shape the key).
    pub async fn hitung(&self, ip: &str) -> Result<Putusan, RedisTidakTersedia> {
        let kunci = format!("{PREFIKS}{ip}");
        let kerja = async {
            let mut conn = self.klien.get_multiplexed_async_connection().await?;
            let hasil: (i64, i64) = self
                .hitung
                .key(&kunci)
                .arg(JENDELA_MS)
                .invoke_async(&mut conn)
                .await?;
            Ok::<_, redis::RedisError>(hasil)
        };
        match tokio::time::timeout(BATAS_WAKTU, kerja).await {
            Ok(Ok((n, _))) if n <= MAKS_PER_JENDELA => Ok(Putusan::Lolos),
            Ok(Ok((_, sisa_ms))) => Ok(Putusan::Ditolak {
                coba_lagi_detik: (sisa_ms.max(0) as u64).div_ceil(1000).max(1),
            }),
            Ok(Err(e)) => {
                tracing::error!(kind = ?e.kind(), "admin: pembatas IP SSO: Redis gagal");
                Err(RedisTidakTersedia)
            }
            Err(_) => {
                tracing::error!("admin: pembatas IP SSO: Redis melewati batas waktu");
                Err(RedisTidakTersedia)
            }
        }
    }
}
