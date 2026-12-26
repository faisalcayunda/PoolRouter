//! The third listener: the admin API on `POOLROUTER_ADMIN_API_ADDR` (Shu,
//! SHAA-196 2026-11-04; ADR-0003 §3.9).
//!
//! It is separate from the downstream API listener (so a downstream client that
//! reaches `8081` cannot reach `/admin/v1`) and from the probe/metrics listener
//! (`POOLROUTER_ADMIN_ADDR`, whose "admin" means probes, not this).
//!
//! The admin router is built from [`AdminState`], which holds the
//! `pr_admin_api` pool only; the downstream router is built from a different
//! state that holds the `pr_api` pool only. The separation is by type, not by
//! convention.

use std::net::SocketAddr;
use std::time::Duration;

use poolrouter_core::admin::AsalUi;
use poolrouter_core::config::Config;
use poolrouter_core::nik_hmac::KunciNikHmac;
use poolrouter_core::secret::Brankas;
use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgSslMode};

use secrecy::ExposeSecret;

use super::dasbor::PrometheusKlien;
use super::oidc::{BatasCache, Layanan};
use super::pembatas::PembatasLogin;
use super::sesi::AdminState;

pub const ADMIN_API_ADDR_VAR: &str = "POOLROUTER_ADMIN_API_ADDR";
pub const DEFAULT_ADMIN_API_ADDR: &str = "127.0.0.1:8082";

/// Resolve the admin API address. `raw` is the variable's value, `None` when
/// unset (default applies). An empty value is an error, not a silent default:
/// a deployment that sets the variable meant to set it. The address may not
/// collide with the other two listeners.
pub fn alamat_listener(
    raw: Option<&str>,
    api: SocketAddr,
    probe: SocketAddr,
) -> Result<SocketAddr, String> {
    let teks = match raw {
        None => DEFAULT_ADMIN_API_ADDR,
        Some(v) if v.trim().is_empty() => {
            return Err(format!("{ADMIN_API_ADDR_VAR} is set but empty"));
        }
        Some(v) => v.trim(),
    };
    let alamat: SocketAddr = teks
        .parse()
        .map_err(|_| format!("{ADMIN_API_ADDR_VAR} is not a socket address"))?;
    for (nama, lain) in [
        ("POOLROUTER_API_ADDR", api),
        ("POOLROUTER_ADMIN_ADDR", probe),
    ] {
        if bentrok(alamat, lain) {
            return Err(format!("{ADMIN_API_ADDR_VAR} collides with {nama}"));
        }
    }
    Ok(alamat)
}

/// Two binds clash when the ports match and the hosts overlap (equal, or
/// either one is the unspecified address that covers the other).
fn bentrok(a: SocketAddr, b: SocketAddr) -> bool {
    a.port() == b.port()
        && (a.ip() == b.ip()
            || a.ip().is_unspecified() && a.is_ipv4() == b.is_ipv4()
            || b.ip().is_unspecified() && a.is_ipv4() == b.is_ipv4())
}

/// The admin pool, separate from the downstream API pool but the same database account (ADR-0001 §7.2).
pub fn pool_admin(cfg: &Config) -> Result<PgPool, String> {
    let ssl: PgSslMode = cfg
        .postgres
        .sslmode
        .parse()
        .map_err(|_| "POOLROUTER_DB_SSLMODE is not a PostgreSQL ssl mode".to_owned())?;
    let opts = PgConnectOptions::new()
        .host(&cfg.postgres.host)
        .port(cfg.postgres.port)
        .database(&cfg.postgres.name)
        .username(&cfg.postgres.user)
        .password(cfg.postgres.password())
        .ssl_mode(ssl);
    Ok(PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(Duration::from_secs(5))
        .connect_lazy_with(opts))
}

/// The dashboard's Prometheus client from `POOLROUTER_PROMETHEUS_URL`: `None` when unset (the
/// dashboard answers 503), an error naming the variable (never its value) when it is not an
/// http(s) URL. `Config` already turns an empty value into `None`.
pub fn prometheus_dari_config(url: Option<&str>) -> Result<Option<PrometheusKlien>, String> {
    url.map(PrometheusKlien::dari_url).transpose()
}

/// Start-up check of the NIK key against the fingerprint stored in the database (S5): the first start registers it, every
/// later one compares it, and a different key is a refusal to start (the pseudonyms it makes would match nothing written
/// before). Uses the `pr_admin_api` pool of the state. No key set (tests): nothing to check.
pub async fn pastikan_sidik_kunci(state: &AdminState) -> Result<(), String> {
    let Some(kunci) = state.kunci_nik.as_deref() else {
        return Ok(());
    };
    poolrouter_core::nik_hmac::pastikan_sidik(&state.pool, kunci)
        .await
        .map_err(|e| format!("POOLROUTER_NIK_HMAC_KEY ditolak: {e}"))
}

pub fn state_admin(cfg: &Config, pool: PgPool, redis: redis::Client) -> Result<AdminState, String> {
    let asal = cfg
        .ui_origin
        .as_deref()
        .ok_or("POOLROUTER_UI_ORIGIN missing")?;
    let asal =
        AsalUi::baru(asal).map_err(|_| "POOLROUTER_UI_ORIGIN is not an origin".to_owned())?;
    // The limiter key is an HMAC under a key the webserver already holds, with
    // its own label (see `pembatas`): no new secret.
    let kunci = cfg
        .secrets
        .get("POOLROUTER_IDEMPOTENCY_HMAC_KEY")
        .ok_or("POOLROUTER_IDEMPOTENCY_HMAC_KEY missing")?;
    let pembatas = PembatasLogin::baru(redis.clone(), kunci.expose_secret().as_bytes());
    // The KEK seals provider secrets (AC-8). It is a startup failure, not a
    // request failure: without it `putSecret` could not keep its promise.
    let kek = cfg
        .secrets
        .get("POOLROUTER_KEK")
        .ok_or("POOLROUTER_KEK missing")?;
    let brankas = Brankas::dari_isi_kek(kek.expose_secret()).map_err(|e| e.to_string())?;
    // Optional. Unset or empty: `getDashboard` answers 503. A value that is not an
    // http(s) URL is a startup failure that names the variable, not its value.
    let prometheus = prometheus_dari_config(cfg.prometheus_url.as_deref())?;
    // The NIK pseudonym key (BE-4): a key that is too short is a startup failure, by variable name.
    let nik = cfg
        .secrets
        .get("POOLROUTER_NIK_HMAC_KEY")
        .ok_or("POOLROUTER_NIK_HMAC_KEY missing")?;
    let kunci_nik = KunciNikHmac::dari_secret(nik.expose_secret())
        .map_err(|e| format!("POOLROUTER_NIK_HMAC_KEY: {e}"))?;
    let mut state = AdminState::baru(pool, asal, pembatas, brankas, redis.clone())
        .dengan_login_password(cfg.admin_login_password)
        .dengan_env(cfg.env)
        .dengan_prometheus(prometheus)
        .dengan_kunci_nik(kunci_nik);
    // SSO is lazy: building the client does no network call, so start and `/readyz` never depend on
    // the identity provider. A key or CA that cannot be read fails startup here, by variable name.
    if let Some(oidc) = &cfg.oidc {
        let ui_origin = cfg
            .ui_origin
            .as_deref()
            .ok_or("POOLROUTER_UI_ORIGIN missing")?;
        state = state.dengan_oidc(Layanan::baru(
            oidc,
            ui_origin,
            redis,
            BatasCache::default(),
        )?);
    }
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn prometheus_url_dari_config_tidak_ada_valid_atau_ditolak_tanpa_nilainya() {
        assert!(prometheus_dari_config(None).unwrap().is_none());
        assert!(
            prometheus_dari_config(Some("http://prometheus:9090"))
                .unwrap()
                .is_some()
        );
        let galat = prometheus_dari_config(Some("ftp://rahasia-host")).unwrap_err();
        assert!(galat.contains("POOLROUTER_PROMETHEUS_URL"), "{galat}");
        assert!(
            !galat.contains("rahasia-host"),
            "nilai tidak boleh ikut ke pesan: {galat}"
        );
        let galat =
            prometheus_dari_config(Some("http://user:kata-sandi@prometheus:9090")).unwrap_err();
        assert!(!galat.contains("kata-sandi"), "{galat}");
    }

    #[test]
    fn default_dipakai_bila_tidak_diset() {
        let r = alamat_listener(None, a("127.0.0.1:8081"), a("127.0.0.1:9090")).unwrap();
        assert_eq!(r, a(DEFAULT_ADMIN_API_ADDR));
    }

    #[test]
    fn nilai_kosong_atau_bukan_alamat_ditolak() {
        let (x, y) = (a("127.0.0.1:8081"), a("127.0.0.1:9090"));
        assert!(alamat_listener(Some(""), x, y).is_err());
        assert!(alamat_listener(Some("  "), x, y).is_err());
        assert!(alamat_listener(Some("bukan-alamat"), x, y).is_err());
    }

    #[test]
    fn bentrok_dengan_listener_lain_ditolak() {
        let (x, y) = (a("0.0.0.0:8081"), a("0.0.0.0:9090"));
        assert!(alamat_listener(Some("0.0.0.0:8081"), x, y).is_err());
        assert!(alamat_listener(Some("127.0.0.1:8081"), x, y).is_err()); // wildcard covers it
        assert!(alamat_listener(Some("0.0.0.0:9090"), x, y).is_err());
        assert!(alamat_listener(Some("0.0.0.0:8082"), x, y).is_ok());
    }

    #[test]
    fn host_berbeda_di_port_sama_tidak_bentrok() {
        let (x, y) = (a("127.0.0.1:8081"), a("127.0.0.1:9090"));
        assert!(alamat_listener(Some("127.0.0.2:8081"), x, y).is_ok());
    }
}
