//! Startup configuration from the environment.
//!
//! Follows "Kontrak env backend PoolRouter v1" (ADR-0001 Addendum A section 4,
//! rev 11 section 7.2):
//! - names are `POOLROUTER_<COMPONENT>_<KEY>`;
//! - secrets arrive as a plain environment variable `<NAME>` (the value comes
//!   first) or, as a fallback, as `<NAME>_FILE` (a path). Setting both makes
//!   startup fail (ADR-0013);
//! - every required variable is checked at startup and errors name the
//!   variable, never its value; an empty secret counts as missing;
//! - one database account serves every component (ADR-0001 section 7.2, amendment of 2026-11-19):
//!   `POOLROUTER_DB_USER` and the secret `POOLROUTER_DB_PASSWORD`.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::str::FromStr;

use secrecy::{ExposeSecret, SecretString};

use crate::admin::kelola_pengguna::username_sah;
use crate::admin::oidc::{AlgIdToken, AturanKlaim, nama_klaim_sah};
use crate::admin::password::KebijakanPassword;
use crate::pem::pem_dari_nilai;

/// Which binary is starting. Decides which variables and secrets are required
/// (contract section 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Component {
    /// Migration job: applies the schema as the same database account the application uses.
    Migrate,
    Webserver,
    Controller,
    Worker,
    /// Admin CLI (seed, ADR-0003 section 3.6c).
    Cli,
}

impl Component {
    fn needs_redis_rabbitmq(self) -> bool {
        matches!(self, Self::Webserver | Self::Controller | Self::Worker)
    }

    fn app_secrets(self) -> &'static [&'static str] {
        match self {
            Self::Webserver => &[KEK, JWT, NIK_HMAC, IDEMPOTENCY_HMAC],
            Self::Controller | Self::Worker => &[KEK],
            Self::Migrate | Self::Cli => &[],
        }
    }
}

const ENV: &str = "POOLROUTER_ENV";
const DB_USER: &str = "POOLROUTER_DB_USER";
const DB_PASSWORD: &str = "POOLROUTER_DB_PASSWORD";
/// Online delete of archived rows used to rest on one role holding DELETE. With one database account that guard is gone,
/// so the archive lanes refuse to start unless this is `ya` (dev and ci; not staging or prod until the guard is redesigned).
const ARSIP_IZINKAN_SATU_AKUN: &str = "POOLROUTER_ARSIP_IZINKAN_SATU_AKUN";
const TOKEN_ISSUER: &str = "POOLROUTER_TOKEN_ISSUER";
const UI_ORIGIN: &str = "POOLROUTER_UI_ORIGIN";
/// Optional Prometheus base URL for the admin dashboard (`getDashboard`). Unset or
/// empty means the dashboard answers 503. The URL itself is validated where it is
/// used (`admin::dasbor::PrometheusKlien::dari_url`).
const PROMETHEUS_URL: &str = "POOLROUTER_PROMETHEUS_URL";
const KEK: &str = "POOLROUTER_KEK";
const JWT: &str = "POOLROUTER_JWT_SIGNING_KEY";
const NIK_HMAC: &str = "POOLROUTER_NIK_HMAC_KEY";
const IDEMPOTENCY_HMAC: &str = "POOLROUTER_IDEMPOTENCY_HMAC_KEY";
const SEED_PASSWORD: &str = "POOLROUTER_SEED_PASSWORD";
/// Removed by ADR-0011 (MFA is never mandatory). It must not be set: a stale `true` would
/// otherwise look like it still enforces something.
const MFA_WAJIB_DIHAPUS: &str = "POOLROUTER_MFA_WAJIB";
/// Which accounts may log in with a password: `semua` (default), `platform_admin` (break-glass
/// only) or `mati` (SSO only). Webserver only.
const ADMIN_LOGIN_PASSWORD: &str = "POOLROUTER_ADMIN_LOGIN_PASSWORD";
const OIDC_ISSUER: &str = "POOLROUTER_OIDC_ISSUER";
const OIDC_CLIENT_ID: &str = "POOLROUTER_OIDC_CLIENT_ID";
const OIDC_CLIENT_SECRET: &str = "POOLROUTER_OIDC_CLIENT_SECRET";
const OIDC_AUTH_METHOD: &str = "POOLROUTER_OIDC_AUTH_METHOD";
const OIDC_CLIENT_KEY: &str = "POOLROUTER_OIDC_CLIENT_KEY";
const OIDC_CLIENT_KEY_ID: &str = "POOLROUTER_OIDC_CLIENT_KEY_ID";
const OIDC_SCOPE: &str = "POOLROUTER_OIDC_SCOPE";
const OIDC_SUBJECT_CLAIM: &str = "POOLROUTER_OIDC_SUBJECT_CLAIM";
/// Standard claims a user or the IdP admin can edit: refused as the account key.
const KLAIM_SUBJEK_BERUBAH: [&str; 5] = [
    "email",
    "preferred_username",
    "name",
    "nickname",
    "phone_number",
];
const OIDC_MFA_CLAIM: &str = "POOLROUTER_OIDC_MFA_CLAIM";
const OIDC_CA_FILE: &str = "POOLROUTER_OIDC_CA_FILE";
const OIDC_ID_TOKEN_ALGS: &str = "POOLROUTER_OIDC_ID_TOKEN_ALGS";
/// The archive lanes of the worker (BE-4): the archive job and the restore worker. They are
/// off unless at least one of these variables is set; once one is, every required one must be, so a half-written setup
/// fails at start instead of archiving nothing. The bucket credentials and the KEK are secrets (value first, `_FILE` as the
/// fallback) and belong to the worker only.
const ARSIP_BUCKET: &str = "POOLROUTER_ARSIP_BUCKET";
const ARSIP_ENDPOINT: &str = "POOLROUTER_ARSIP_ENDPOINT";
const ARSIP_REGION: &str = "POOLROUTER_ARSIP_REGION";
const ARSIP_ALLOW_HTTP: &str = "POOLROUTER_ARSIP_ALLOW_HTTP";
// Two bucket credentials (ADR-0006 amendment): the archive lane may put, get and head; the restore lane may only get and
// head. Neither may delete (bucket versioning is the recovery path), and the two must be different identities.
const ARSIP_JOB_ACCESS_KEY_ID: &str = "POOLROUTER_ARSIP_JOB_ACCESS_KEY_ID";
const ARSIP_JOB_SECRET_ACCESS_KEY: &str = "POOLROUTER_ARSIP_JOB_SECRET_ACCESS_KEY";
const ARSIP_RESTORE_ACCESS_KEY_ID: &str = "POOLROUTER_ARSIP_RESTORE_ACCESS_KEY_ID";
const ARSIP_RESTORE_SECRET_ACCESS_KEY: &str = "POOLROUTER_ARSIP_RESTORE_SECRET_ACCESS_KEY";
const ARSIP_KEK: &str = "POOLROUTER_ARSIP_KEK";
const ARSIP_RAHASIA: [&str; 5] = [
    ARSIP_JOB_ACCESS_KEY_ID,
    ARSIP_JOB_SECRET_ACCESS_KEY,
    ARSIP_RESTORE_ACCESS_KEY_ID,
    ARSIP_RESTORE_SECRET_ACCESS_KEY,
    ARSIP_KEK,
];
const ARSIP_REGION_BAWAAN: &str = "us-east-1";
const REDIS_PASSWORD: &str = "POOLROUTER_REDIS_PASSWORD";
const RABBITMQ_PASSWORD: &str = "POOLROUTER_RABBITMQ_PASSWORD";

/// First platform_admin, created by the migrate job when `admin_user` is empty (ADR-0013).
/// The username is not a secret; the password follows the secret rules.
const BOOTSTRAP_ADMIN_USERNAME: &str = "POOLROUTER_BOOTSTRAP_ADMIN_USERNAME";
const BOOTSTRAP_ADMIN_PASSWORD: &str = "POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD";
/// Public template values start with this prefix (`GANTI-DI-HOST-TARGET`, `GANTI-LEWAT-DEV-ENV-GEN`). A secret
/// that still carries it was never filled in, and its value is published in the repository.
const PLACEHOLDER_PREFIX: &str = "GANTI-";

/// Deployment environment (ADR-0003 section 3.6c, R-12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Environment {
    Dev,
    Ci,
    Staging,
    Poc,
    Prod,
}

impl FromStr for Environment {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        match s {
            "dev" => Ok(Self::Dev),
            "ci" => Ok(Self::Ci),
            "staging" => Ok(Self::Staging),
            "poc" => Ok(Self::Poc),
            "prod" => Ok(Self::Prod),
            _ => Err(()),
        }
    }
}

impl Environment {
    /// Only dev and ci may carry a seed password.
    pub const fn allows_seed(self) -> bool {
        matches!(self, Self::Dev | Self::Ci)
    }

    /// Only dev and ci may point `POOLROUTER_OIDC_ISSUER` at a plain `http://` issuer (the compose
    /// mock IdP); every other environment needs TLS to the identity provider.
    pub const fn allows_plain_http_idp(self) -> bool {
        matches!(self, Self::Dev | Self::Ci)
    }
}

/// Where the environment and secret files come from. Tests use a map.
pub trait Source {
    fn var(&self, name: &str) -> Option<String>;
    fn read_file(&self, path: &str) -> io::Result<String>;
}

/// The real process environment and filesystem.
pub struct ProcessSource;

impl Source for ProcessSource {
    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
    fn read_file(&self, path: &str) -> io::Result<String> {
        std::fs::read_to_string(path)
    }
}

/// One thing wrong with the configuration. Carries variable names only; a
/// value must never end up here (contract rule 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// Required variable is unset or empty.
    Missing(String),
    /// Variable is set but not a valid value (the value is not echoed).
    Invalid(String),
    /// The `_FILE` variable points at a file that cannot be read.
    SecretUnreadable(String),
    /// The `_FILE` variable points at an empty file.
    SecretEmpty(String),
    /// Variable must not be set for this component or environment.
    NotAllowed(String),
    /// The variable is understood but this value is refused; `alasan` says why. A static text:
    /// never a configured value.
    Ditolak { var: String, alasan: &'static str },
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(v) => write!(f, "{v}: required but missing or empty"),
            Self::Invalid(v) => write!(f, "{v}: invalid value"),
            Self::SecretUnreadable(v) => write!(f, "{v}: file cannot be read"),
            Self::SecretEmpty(v) => write!(f, "{v}: file is empty"),
            Self::NotAllowed(v) => write!(f, "{v}: not allowed here"),
            Self::Ditolak { var, alasan } => write!(f, "{var}: {alasan}"),
        }
    }
}

/// All problems found, so an operator fixes them in one round.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub struct ConfigError {
    pub problems: Vec<Problem>,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid configuration:")?;
        for p in &self.problems {
            write!(f, " [{p}]")?;
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct PostgresConfig {
    pub host: String,
    pub port: u16,
    pub name: String,
    pub sslmode: String,
    /// The one database account every component connects as.
    pub user: String,
    pub password: SecretString,
}

#[derive(Debug)]
pub struct RedisConfig {
    pub host: String,
    pub port: u16,
    pub password: SecretString,
}

#[derive(Debug)]
pub struct RabbitmqConfig {
    pub host: String,
    pub port: u16,
    pub vhost: String,
    pub user: String,
    pub password: SecretString,
}

#[derive(Debug)]
pub struct Config {
    pub env: Environment,
    pub postgres: PostgresConfig,
    pub redis: Option<RedisConfig>,
    pub rabbitmq: Option<RabbitmqConfig>,
    /// Webserver only.
    pub token_issuer: Option<String>,
    pub ui_origin: Option<String>,
    /// Webserver only, optional: base URL of the Prometheus the dashboard reads.
    pub prometheus_url: Option<String>,
    /// Application secrets keyed by variable name without `_FILE`
    /// (for example `POOLROUTER_KEK`).
    pub secrets: BTreeMap<&'static str, SecretString>,
    /// Admin CLI seed password, dev and ci only.
    pub seed_password: Option<SecretString>,
    /// Migrate only: the first platform_admin to create when `admin_user` is empty (ADR-0013).
    pub bootstrap_admin: Option<BootstrapAdmin>,
    /// Webserver only: who may log in with a password (`POOLROUTER_ADMIN_LOGIN_PASSWORD`).
    pub admin_login_password: LoginPassword,
    /// Webserver and CLI: the OIDC issuer (`POOLROUTER_OIDC_ISSUER`), `None` when SSO is off. The
    /// CLI needs it alone, to name the issuer of a link it writes.
    pub oidc_issuer: Option<String>,
    /// Webserver only: the complete SSO setup; `Some` exactly when `oidc_issuer` is.
    pub oidc: Option<OidcConfig>,
    /// Worker only: the archive and restore lanes; `Some` exactly when they are configured (BE-4).
    pub arsip: Option<ArsipConfig>,
}

/// Everything the archive job and the restore worker need beyond the database account.
#[derive(Debug)]
pub struct ArsipConfig {
    pub bucket: String,
    /// S3-compatible endpoint (MinIO, OBS Huawei); `None` means AWS.
    pub endpoint: Option<String>,
    pub region: String,
    /// A plain `http://` endpoint; allowed in dev and ci only.
    pub allow_http: bool,
    /// Archive lane: may put, get and head objects, never delete.
    pub job: KredensialBucket,
    /// Restore lane: may get and head objects only.
    pub restore: KredensialBucket,
    /// The key that wraps each object's data key (`POOLROUTER_ARSIP_KEK`, same forms as `POOLROUTER_KEK`).
    pub kek: SecretString,
    /// `POOLROUTER_NIK_HMAC_KEY`: the archive job hashes every NIK with it, restore requests are matched with it.
    pub nik_hmac_key: SecretString,
}

/// One S3 access key pair. `Debug` is safe: both halves are [`SecretString`].
#[derive(Debug)]
pub struct KredensialBucket {
    pub access_key_id: SecretString,
    pub secret_access_key: SecretString,
}

/// How the client proves itself at the token endpoint (`POOLROUTER_OIDC_AUTH_METHOD`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MetodeAuthKlien {
    /// `client_id` and `client_secret` in the form body (default).
    #[default]
    SecretPost,
    /// HTTP Basic with the client id and secret.
    SecretBasic,
    /// A signed `client_assertion` (RFC 7523) made with `POOLROUTER_OIDC_CLIENT_KEY`.
    PrivateKeyJwt,
}

impl MetodeAuthKlien {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SecretPost => "client_secret_post",
            Self::SecretBasic => "client_secret_basic",
            Self::PrivateKeyJwt => "private_key_jwt",
        }
    }

    fn dari_teks(teks: &str) -> Option<Self> {
        match teks {
            "client_secret_post" => Some(Self::SecretPost),
            "client_secret_basic" => Some(Self::SecretBasic),
            "private_key_jwt" => Some(Self::PrivateKeyJwt),
            _ => None,
        }
    }
}

/// `POOLROUTER_OIDC_*` for the webserver (ADR-0011). Present only when an issuer is configured.
/// `Debug` shows no secret: both secrets are `SecretString`.
#[derive(Debug)]
pub struct OidcConfig {
    /// Exactly as configured, trailing slash included: the `iss` claim is compared to it.
    pub issuer: String,
    pub client_id: String,
    pub metode_auth: MetodeAuthKlien,
    /// Set for `client_secret_post` and `client_secret_basic`.
    pub client_secret: Option<SecretString>,
    /// PEM text of the private key, set for `private_key_jwt`.
    pub client_key: Option<SecretString>,
    /// `kid` put in the client assertion header, when the IdP needs one.
    pub client_key_id: Option<String>,
    /// Space separated, always contains `openid`.
    pub scope: String,
    /// The ID token claim that identifies the account (`sub` unless configured).
    pub subject_claim: String,
    /// The rule that says the ID token proves a second factor (`None` = never trusted).
    pub mfa_claim: Option<AturanKlaim>,
    /// Signature algorithms accepted for the ID token (default `RS256`).
    pub algs: Vec<AlgIdToken>,
    /// PEM of an extra trusted CA, from `POOLROUTER_OIDC_CA_FILE`.
    pub ca_pem: Option<String>,
}

/// `POOLROUTER_BOOTSTRAP_ADMIN_USERNAME` and `_PASSWORD`, set together. The password already
/// passed the F0 password policy when this value exists.
#[derive(Debug)]
pub struct BootstrapAdmin {
    pub username: String,
    pub password: SecretString,
}

/// `POOLROUTER_ADMIN_LOGIN_PASSWORD`. The SSO flow does not depend on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoginPassword {
    /// Every active account (default).
    #[default]
    Semua,
    /// Accounts holding the `platform_admin` role only: the break-glass path.
    PlatformAdmin,
    /// No password login at all. Refused at startup until an OIDC issuer can be configured.
    Mati,
}

impl LoginPassword {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Semua => "semua",
            Self::PlatformAdmin => "platform_admin",
            Self::Mati => "mati",
        }
    }

    fn dari_teks(teks: &str) -> Option<Self> {
        match teks {
            "semua" => Some(Self::Semua),
            "platform_admin" => Some(Self::PlatformAdmin),
            "mati" => Some(Self::Mati),
            _ => None,
        }
    }
}

impl Config {
    /// Load for `component` from the process environment.
    pub fn from_env(component: Component) -> Result<Self, ConfigError> {
        Self::load(component, &ProcessSource)
    }

    pub fn load(component: Component, src: &dyn Source) -> Result<Self, ConfigError> {
        let mut r = Reader {
            src,
            problems: Vec::new(),
        };

        let env = r.env();

        let (token_issuer, ui_origin) = if component == Component::Webserver {
            (r.text(TOKEN_ISSUER), r.text(UI_ORIGIN))
        } else {
            (None, None)
        };

        let prometheus_url = if component == Component::Webserver {
            r.nonempty(PROMETHEUS_URL).map(|v| v.trim().to_owned())
        } else {
            None
        };

        let arsip_aktif = component == Component::Worker && r.arsip_aktif();
        let postgres = r.postgres();

        let (redis, rabbitmq) = if component.needs_redis_rabbitmq() {
            (r.redis(), r.rabbitmq())
        } else {
            (None, None)
        };

        let mut secrets = BTreeMap::new();
        for name in component.app_secrets() {
            if let Some(s) = r.secret_required(name) {
                secrets.insert(*name, s);
            }
        }

        let seed_password = r.seed(component, env);
        r.tolak_di_luar_migrate(component);
        r.tolak_secret_oidc_di_luar_webserver(component);
        r.tolak_secret_arsip_di_luar_worker(component);
        r.tolak_kunci_nik_di_luar_pemakainya(component);
        let arsip = if arsip_aktif { r.arsip(env) } else { None };
        let bootstrap_admin = r.bootstrap_admin(component);
        r.tolak_mfa_wajib();
        // SSO is read before the password flag: `mati` is valid only while an issuer is set.
        let oidc_issuer = if matches!(component, Component::Webserver | Component::Cli) {
            r.oidc_issuer(env)
        } else {
            None
        };
        let oidc = match (&oidc_issuer, component) {
            (Some(issuer), Component::Webserver) => r.oidc(issuer),
            _ => None,
        };
        let admin_login_password = if component == Component::Webserver {
            r.admin_login_password(oidc_issuer.is_some())
        } else {
            LoginPassword::default()
        };

        if !r.problems.is_empty() {
            return Err(ConfigError {
                problems: r.problems,
            });
        }
        // No problems means every Option above was Some; the fallbacks keep
        // this panic-free if that ever changes.
        let (Some(env), Some(postgres)) = (env, postgres) else {
            return Err(ConfigError {
                problems: vec![Problem::Invalid("configuration".into())],
            });
        };
        Ok(Self {
            env,
            postgres,
            redis,
            rabbitmq,
            token_issuer,
            ui_origin,
            prometheus_url,
            secrets,
            seed_password,
            bootstrap_admin,
            admin_login_password,
            oidc_issuer,
            oidc,
            arsip,
        })
    }
}

struct Reader<'a> {
    src: &'a dyn Source,
    problems: Vec<Problem>,
}

impl Reader<'_> {
    fn nonempty(&self, name: &str) -> Option<String> {
        self.src.var(name).filter(|v| !v.trim().is_empty())
    }

    fn text(&mut self, name: &str) -> Option<String> {
        let v = self.nonempty(name);
        if v.is_none() {
            self.problems.push(Problem::Missing(name.into()));
        }
        v
    }

    fn port(&mut self, name: &str) -> Option<u16> {
        let raw = self.text(name)?;
        match raw.trim().parse::<u16>() {
            Ok(p) if p != 0 => Some(p),
            _ => {
                self.problems.push(Problem::Invalid(name.into()));
                None
            }
        }
    }

    fn env(&mut self) -> Option<Environment> {
        let raw = self.text(ENV)?;
        match raw.parse() {
            Ok(e) => Some(e),
            Err(()) => {
                self.problems.push(Problem::Invalid(ENV.into()));
                None
            }
        }
    }

    /// Optional secret: value first, then `<name>_FILE`. Unset gives `None` without a problem; a
    /// refused or unreadable source records the problem and gives `None`.
    fn secret(&mut self, name: &str) -> Option<SecretString> {
        match lookup_secret(self.src, name) {
            Ok(found) => found,
            Err(p) => {
                self.problems.push(p);
                None
            }
        }
    }

    /// Required secret: like [`Self::secret`], and unset is `Missing(<name>)`.
    fn secret_required(&mut self, name: &str) -> Option<SecretString> {
        match lookup_secret(self.src, name) {
            Ok(Some(s)) => Some(s),
            Ok(None) => {
                self.problems.push(Problem::Missing(name.into()));
                None
            }
            Err(p) => {
                self.problems.push(p);
                None
            }
        }
    }

    fn postgres(&mut self) -> Option<PostgresConfig> {
        let host = self.text("POOLROUTER_DB_HOST");
        let port = self.port("POOLROUTER_DB_PORT");
        let name = self.text("POOLROUTER_DB_NAME");
        let sslmode = self.text("POOLROUTER_DB_SSLMODE");
        let user = self.text(DB_USER);
        let password = self.secret_required(DB_PASSWORD);
        Some(PostgresConfig {
            host: host?,
            port: port?,
            name: name?,
            sslmode: sslmode?,
            user: user?,
            password: password?,
        })
    }

    fn redis(&mut self) -> Option<RedisConfig> {
        let host = self.text("POOLROUTER_REDIS_HOST");
        let port = self.port("POOLROUTER_REDIS_PORT");
        let password = self.secret_required(REDIS_PASSWORD);
        Some(RedisConfig {
            host: host?,
            port: port?,
            password: password?,
        })
    }

    fn rabbitmq(&mut self) -> Option<RabbitmqConfig> {
        let host = self.text("POOLROUTER_RABBITMQ_HOST");
        let port = self.port("POOLROUTER_RABBITMQ_PORT");
        let vhost = self.text("POOLROUTER_RABBITMQ_VHOST");
        let user = self.text("POOLROUTER_RABBITMQ_USER");
        let password = self.secret_required(RABBITMQ_PASSWORD);
        Some(RabbitmqConfig {
            host: host?,
            port: port?,
            vhost: vhost?,
            user: user?,
            password: password?,
        })
    }

    /// Seed password: admin CLI in dev and ci only. Optional there; refused
    /// everywhere else, in either form.
    fn seed(&mut self, component: Component, env: Option<Environment>) -> Option<SecretString> {
        let file_var = format!("{SEED_PASSWORD}_FILE");
        let by_value = self.nonempty(SEED_PASSWORD).is_some();
        let by_file = self.nonempty(&file_var).is_some();
        if !by_value && !by_file {
            return None;
        }
        let allowed = component == Component::Cli && env.is_some_and(Environment::allows_seed);
        if !allowed {
            if by_value {
                self.problems
                    .push(Problem::NotAllowed(SEED_PASSWORD.into()));
            }
            if by_file {
                self.problems.push(Problem::NotAllowed(file_var));
            }
            return None;
        }
        self.secret(SEED_PASSWORD)
    }

    /// First platform_admin for the migrate job (ADR-0013). Both variables or neither; the
    /// password must pass the F0 policy and the username `username_sah` (`[a-z0-9._-]{3,100}`), so a bad pair
    /// stops the job before the database is touched. Values are never echoed.
    fn bootstrap_admin(&mut self, component: Component) -> Option<BootstrapAdmin> {
        if component != Component::Migrate {
            return None;
        }
        let username = self
            .nonempty(BOOTSTRAP_ADMIN_USERNAME)
            .map(|v| v.trim().to_owned());
        let password = match lookup_secret(self.src, BOOTSTRAP_ADMIN_PASSWORD) {
            Ok(found) => found,
            Err(p) => {
                // Both forms set, or an unreadable file: that is the problem to report.
                self.problems.push(p);
                return None;
            }
        };
        let (username, password) = match (username, password) {
            (None, None) => return None,
            (Some(u), Some(p)) => (u, p),
            (Some(_), None) => {
                self.problems.push(Problem::Ditolak {
                    var: BOOTSTRAP_ADMIN_PASSWORD.into(),
                    alasan: "required when POOLROUTER_BOOTSTRAP_ADMIN_USERNAME is set",
                });
                return None;
            }
            (None, Some(_)) => {
                self.problems.push(Problem::Ditolak {
                    var: BOOTSTRAP_ADMIN_USERNAME.into(),
                    alasan: "required when POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD is set",
                });
                return None;
            }
        };
        let mut ok = true;
        // Only the value form travels through `--env-file`, which rewrites `$` and drops what follows `#`
        // or inside quotes. A password stored in the database that differs from the one typed would lock
        // the first admin out, so refuse it here, before the database is touched.
        if self.nonempty(BOOTSTRAP_ADMIN_PASSWORD).is_some()
            && password
                .expose_secret()
                .chars()
                .any(|c| c.is_whitespace() || matches!(c, '$' | '#' | '"' | '\''))
        {
            self.problems.push(Problem::Ditolak {
                var: BOOTSTRAP_ADMIN_PASSWORD.into(),
                alasan: "must not contain `$`, `#`, whitespace or quotes (`--env-file` would change it); use hex or alphanumeric",
            });
            ok = false;
        }
        if !username_sah(&username) {
            self.problems
                .push(Problem::Invalid(BOOTSTRAP_ADMIN_USERNAME.into()));
            ok = false;
        }
        if KebijakanPassword::f0()
            .periksa(password.expose_secret())
            .is_err()
        {
            self.problems
                .push(Problem::Invalid(BOOTSTRAP_ADMIN_PASSWORD.into()));
            ok = false;
        }
        ok.then_some(BootstrapAdmin { username, password })
    }

    /// The first-admin pair belongs to the migrate job alone. Any other component that finds one of them
    /// (in either form) refuses to start, so a misconfigured container cannot quietly hold a standing admin credential.
    fn tolak_di_luar_migrate(&mut self, component: Component) {
        if component == Component::Migrate {
            return;
        }
        for var in [
            BOOTSTRAP_ADMIN_USERNAME,
            BOOTSTRAP_ADMIN_PASSWORD,
            "POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD_FILE",
        ] {
            if self.nonempty(var).is_some() {
                self.problems.push(Problem::NotAllowed(var.into()));
            }
        }
    }

    /// ADR-0011: `POOLROUTER_MFA_WAJIB` no longer exists. A non-empty value (true or false) is
    /// refused in every component, so an environment that still sets it fails loudly instead of
    /// running without the enforcement its operator believes is on.
    fn tolak_mfa_wajib(&mut self) {
        if self.nonempty(MFA_WAJIB_DIHAPUS).is_some() {
            self.problems.push(Problem::Ditolak {
                var: MFA_WAJIB_DIHAPUS.into(),
                alasan: "POOLROUTER_MFA_WAJIB was removed; MFA is no longer mandatory (ADR-0011); unset it",
            });
        }
    }

    /// Read `POOLROUTER_ADMIN_LOGIN_PASSWORD`. Unset or empty is `semua`.
    ///
    /// `mati` leaves the admin UI with SSO as its only way in, so it is valid only while an OIDC
    /// issuer is configured (`sso_aktif`). Without one it is refused at startup.
    fn admin_login_password(&mut self, sso_aktif: bool) -> LoginPassword {
        let Some(raw) = self.nonempty(ADMIN_LOGIN_PASSWORD) else {
            return LoginPassword::default();
        };
        match LoginPassword::dari_teks(raw.trim()) {
            Some(LoginPassword::Mati) if !sso_aktif => {
                self.problems.push(Problem::Ditolak {
                    var: ADMIN_LOGIN_PASSWORD.into(),
                    alasan: "`mati` needs SSO: set POOLROUTER_OIDC_ISSUER (nobody could log in otherwise)",
                });
                LoginPassword::default()
            }
            Some(nilai) => nilai,
            None => {
                self.problems
                    .push(Problem::Invalid(ADMIN_LOGIN_PASSWORD.into()));
                LoginPassword::default()
            }
        }
    }

    /// The OIDC client secret and key belong to the webserver alone (ADR-0011, like the
    /// first-admin pair): every other component that finds one, in either form,
    /// refuses to start. `backend-cli` gets the issuer only.
    /// Is any archive variable set (a secret in either form)? Then the lanes are meant to run.
    fn arsip_aktif(&self) -> bool {
        [ARSIP_BUCKET, ARSIP_ENDPOINT, ARSIP_REGION, ARSIP_ALLOW_HTTP]
            .into_iter()
            .any(|v| self.nonempty(v).is_some())
            || ARSIP_RAHASIA.into_iter().any(|v| {
                self.nonempty(v).is_some() || self.nonempty(&format!("{v}_FILE")).is_some()
            })
    }

    /// The archive lanes of the worker. Every problem names the variable, never a value.
    fn arsip(&mut self, deployment: Option<Environment>) -> Option<ArsipConfig> {
        if self
            .nonempty(ARSIP_IZINKAN_SATU_AKUN)
            .as_deref()
            .map(str::trim)
            != Some("ya")
        {
            self.problems.push(Problem::Ditolak {
                var: ARSIP_IZINKAN_SATU_AKUN.into(),
                alasan: "the archive lanes delete online rows and, with one database account, nothing in the database limits who may delete; set it to `ya` only in dev or ci, never in staging or prod until the delete guard is redesigned",
            });
        }
        let bucket = self.text(ARSIP_BUCKET);
        let endpoint = self.nonempty(ARSIP_ENDPOINT).map(|v| v.trim().to_owned());
        let region = self
            .nonempty(ARSIP_REGION)
            .map_or_else(|| ARSIP_REGION_BAWAAN.to_owned(), |v| v.trim().to_owned());
        let allow_http = match self.nonempty(ARSIP_ALLOW_HTTP).as_deref().map(str::trim) {
            None | Some("false") => false,
            Some("true") if deployment.is_some_and(Environment::allows_plain_http_idp) => true,
            Some("true") => {
                self.problems.push(Problem::Ditolak {
                    var: ARSIP_ALLOW_HTTP.into(),
                    alasan: "plain http to the archive bucket is allowed in dev and ci only",
                });
                false
            }
            Some(_) => {
                self.problems
                    .push(Problem::Invalid(ARSIP_ALLOW_HTTP.into()));
                false
            }
        };
        if !allow_http
            && endpoint
                .as_deref()
                .is_some_and(|e| e.to_ascii_lowercase().starts_with("http://"))
        {
            self.problems.push(Problem::Ditolak {
                var: ARSIP_ENDPOINT.into(),
                alasan: "an http:// endpoint needs POOLROUTER_ARSIP_ALLOW_HTTP=true (dev and ci only); use https://",
            });
        }
        let job = self.kredensial_bucket(ARSIP_JOB_ACCESS_KEY_ID, ARSIP_JOB_SECRET_ACCESS_KEY);
        let restore =
            self.kredensial_bucket(ARSIP_RESTORE_ACCESS_KEY_ID, ARSIP_RESTORE_SECRET_ACCESS_KEY);
        // One identity for both lanes would make the read-only lane as strong as the writing one.
        if let (Some(j), Some(r)) = (&job, &restore)
            && j.access_key_id.expose_secret() == r.access_key_id.expose_secret()
        {
            self.problems.push(Problem::Ditolak {
                var: ARSIP_RESTORE_ACCESS_KEY_ID.into(),
                alasan: "the restore lane needs its own bucket credential, different from the archive lane's",
            });
        }
        let kek = self.secret_required(ARSIP_KEK);
        let nik_hmac_key = self.secret_required(NIK_HMAC);
        Some(ArsipConfig {
            bucket: bucket?,
            endpoint,
            region,
            allow_http,
            job: job?,
            restore: restore?,
            kek: kek?,
            nik_hmac_key: nik_hmac_key?,
        })
    }

    /// Both halves of one bucket credential are read (and reported) even when the first is missing.
    fn kredensial_bucket(&mut self, id: &str, rahasia: &str) -> Option<KredensialBucket> {
        let access_key_id = self.secret_required(id);
        let secret_access_key = self.secret_required(rahasia);
        Some(KredensialBucket {
            access_key_id: access_key_id?,
            secret_access_key: secret_access_key?,
        })
    }

    /// The NIK pseudonym key (`POOLROUTER_NIK_HMAC_KEY`) belongs to the two components that hash NIKs, the webserver and the
    /// worker (the archive job). The controller, the migrate job and `backend-cli` never make a pseudonym, so a key found
    /// there, in either form, is a leak of scope: they refuse to start.
    fn tolak_kunci_nik_di_luar_pemakainya(&mut self, component: Component) {
        if matches!(component, Component::Webserver | Component::Worker) {
            return;
        }
        for var in [NIK_HMAC.to_owned(), format!("{NIK_HMAC}_FILE")] {
            if self.nonempty(&var).is_some() {
                self.problems.push(Problem::NotAllowed(var));
            }
        }
    }

    /// The bucket credentials and the archive KEK are the worker's alone, in both forms.
    fn tolak_secret_arsip_di_luar_worker(&mut self, component: Component) {
        if component == Component::Worker {
            return;
        }
        for v in ARSIP_RAHASIA {
            for var in [v.to_owned(), format!("{v}_FILE")] {
                if self.nonempty(&var).is_some() {
                    self.problems.push(Problem::NotAllowed(var));
                }
            }
        }
    }

    fn tolak_secret_oidc_di_luar_webserver(&mut self, component: Component) {
        if component == Component::Webserver {
            return;
        }
        for var in [
            OIDC_CLIENT_SECRET,
            "POOLROUTER_OIDC_CLIENT_SECRET_FILE",
            OIDC_CLIENT_KEY,
            "POOLROUTER_OIDC_CLIENT_KEY_FILE",
        ] {
            if self.nonempty(var).is_some() {
                self.problems.push(Problem::NotAllowed(var.into()));
            }
        }
    }

    /// `POOLROUTER_OIDC_ISSUER`: empty or unset is "SSO off". The value is kept exactly as written
    /// (a trailing slash counts), because the ID token's `iss` is compared with it.
    fn oidc_issuer(&mut self, deployment: Option<Environment>) -> Option<String> {
        let issuer = self.nonempty(OIDC_ISSUER)?.trim().to_owned();
        if issuer_sah(&issuer, deployment) {
            Some(issuer)
        } else {
            self.problems.push(Problem::Invalid(OIDC_ISSUER.into()));
            None
        }
    }

    /// An opaque identifier from the environment (client id, key id): short, no whitespace or
    /// control characters. A bad value is recorded under `var`.
    fn pengenal(&mut self, var: &str, nilai: Option<String>) -> Option<String> {
        match nilai {
            Some(v) if v.len() > 255 || v.chars().any(|c| c.is_whitespace() || c.is_control()) => {
                self.problems.push(Problem::Invalid(var.into()));
                None
            }
            other => other,
        }
    }

    /// The rest of the SSO setup, read only when an issuer is set. Every problem is collected, and
    /// none carries a value.
    fn oidc(&mut self, issuer: &str) -> Option<OidcConfig> {
        let client_id = self.text(OIDC_CLIENT_ID).map(|v| v.trim().to_owned());
        let client_id = self.pengenal(OIDC_CLIENT_ID, client_id);

        let metode = match self.nonempty(OIDC_AUTH_METHOD) {
            None => Some(MetodeAuthKlien::default()),
            Some(raw) => {
                let m = MetodeAuthKlien::dari_teks(raw.trim());
                if m.is_none() {
                    self.problems
                        .push(Problem::Invalid(OIDC_AUTH_METHOD.into()));
                }
                m
            }
        };

        let (mut client_secret, mut client_key) = (None, None);
        let mut kredensial_ok = metode.is_some();
        match metode {
            Some(MetodeAuthKlien::SecretPost | MetodeAuthKlien::SecretBasic) => {
                client_secret = self.secret_required(OIDC_CLIENT_SECRET);
                kredensial_ok = client_secret.is_some();
            }
            Some(MetodeAuthKlien::PrivateKeyJwt) => {
                client_key = match self.secret_required(OIDC_CLIENT_KEY) {
                    Some(nilai) => match pem_dari_nilai(nilai.expose_secret()) {
                        Ok(pem) => Some(pem),
                        Err(_) => {
                            self.problems.push(Problem::Invalid(OIDC_CLIENT_KEY.into()));
                            None
                        }
                    },
                    None => None,
                };
                kredensial_ok = client_key.is_some();
            }
            None => {}
        }

        let client_key_id = self
            .nonempty(OIDC_CLIENT_KEY_ID)
            .map(|v| v.trim().to_owned());
        let client_key_id = self.pengenal(OIDC_CLIENT_KEY_ID, client_key_id);
        let key_id_ok = client_key_id.is_some() || self.nonempty(OIDC_CLIENT_KEY_ID).is_none();

        let scope = match self.nonempty(OIDC_SCOPE) {
            None => Some("openid".to_owned()),
            Some(raw) => {
                let s = scope_sah(&raw);
                if s.is_none() {
                    self.problems.push(Problem::Invalid(OIDC_SCOPE.into()));
                }
                s
            }
        };

        let subject_claim = match self.nonempty(OIDC_SUBJECT_CLAIM) {
            None => Some("sub".to_owned()),
            Some(raw) => {
                let nama = raw.trim();
                if !nama_klaim_sah(nama) {
                    self.problems
                        .push(Problem::Invalid(OIDC_SUBJECT_CLAIM.into()));
                    None
                } else if KLAIM_SUBJEK_BERUBAH
                    .iter()
                    .any(|k| k.eq_ignore_ascii_case(nama))
                {
                    // The subject is the account key. A claim the user or the IdP admin can edit
                    // would let them take another account's subject.
                    self.problems.push(Problem::Ditolak {
                        var: OIDC_SUBJECT_CLAIM.into(),
                        alasan: "must be an immutable claim (default `sub`); email, preferred_username, name, nickname and phone_number can be changed",
                    });
                    None
                } else {
                    Some(nama.to_owned())
                }
            }
        };

        let (mfa_claim, mfa_claim_ok) = match self.nonempty(OIDC_MFA_CLAIM) {
            None => (None, true),
            Some(raw) => match raw.parse::<AturanKlaim>() {
                Ok(aturan) => (Some(aturan), true),
                Err(_) => {
                    self.problems.push(Problem::Invalid(OIDC_MFA_CLAIM.into()));
                    (None, false)
                }
            },
        };

        let algs = match self.nonempty(OIDC_ID_TOKEN_ALGS) {
            None => Some(vec![AlgIdToken::Rs256]),
            Some(raw) => {
                let a = daftar_alg(&raw);
                if a.is_none() {
                    self.problems
                        .push(Problem::Invalid(OIDC_ID_TOKEN_ALGS.into()));
                }
                a
            }
        };

        let (ca_pem, ca_ok) = match self.nonempty(OIDC_CA_FILE) {
            None => (None, true),
            Some(path) => match self.src.read_file(path.trim()) {
                Ok(teks) if teks.contains("-----BEGIN CERTIFICATE-----") => (Some(teks), true),
                Ok(_) => {
                    self.problems.push(Problem::Invalid(OIDC_CA_FILE.into()));
                    (None, false)
                }
                Err(_) => {
                    self.problems
                        .push(Problem::SecretUnreadable(OIDC_CA_FILE.into()));
                    (None, false)
                }
            },
        };

        if !(kredensial_ok && key_id_ok && mfa_claim_ok && ca_ok) {
            return None;
        }
        Some(OidcConfig {
            issuer: issuer.to_owned(),
            client_id: client_id?,
            metode_auth: metode?,
            client_secret,
            client_key,
            client_key_id,
            scope: scope?,
            subject_claim: subject_claim?,
            mfa_claim,
            algs: algs?,
            ca_pem,
        })
    }
}

/// An issuer URL: `https` (or `http` in dev and ci), a host, no credentials, query or fragment,
/// printable ASCII, and short enough for the `admin_user_sso.issuer` column.
fn issuer_sah(issuer: &str, deployment: Option<Environment>) -> bool {
    if issuer.len() > 512 || !issuer.bytes().all(|b| b.is_ascii_graphic()) {
        return false;
    }
    let Ok(url) = reqwest::Url::parse(issuer) else {
        return false;
    };
    let skema = match url.scheme() {
        "https" => true,
        "http" => deployment.is_some_and(Environment::allows_plain_http_idp),
        _ => false,
    };
    skema
        && url.host_str().is_some_and(|h| !h.is_empty())
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
}

/// RFC 6749 scope tokens, space separated, with `openid` among them. Returned with single spaces.
fn scope_sah(raw: &str) -> Option<String> {
    let token_sah = |t: &str| {
        t.bytes()
            .all(|b| matches!(b, 0x21 | 0x23..=0x5B | 0x5D..=0x7E))
    };
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    (tokens.contains(&"openid") && tokens.iter().all(|t| token_sah(t))).then(|| tokens.join(" "))
}

/// `RS256,ES256`: comma separated, each one of the two allowed algorithms, duplicates dropped.
fn daftar_alg(raw: &str) -> Option<Vec<AlgIdToken>> {
    let mut hasil: Vec<AlgIdToken> = Vec::new();
    for bagian in raw.split(',') {
        let alg = bagian.trim().parse::<AlgIdToken>().ok()?;
        if !hasil.contains(&alg) {
            hasil.push(alg);
        }
    }
    Some(hasil)
}

/// Look a secret up: the value `<name>` first, then the file named by `<name>_FILE`.
///
/// - Neither set (or blank): `Ok(None)`.
/// - Both set: refused, so a stale variable never silently wins over the other form.
/// - A trailing `\r\n` is trimmed from both forms alike, so an HMAC key does not change when an
///   operator moves between them.
/// - A value starting with `GANTI-` is a public template placeholder and is refused, in both forms.
/// - Failures name the variable only (`<name>` for a value, `<name>_FILE` for the file).
pub fn lookup_secret(src: &dyn Source, name: &str) -> Result<Option<SecretString>, Problem> {
    let file_var = format!("{name}_FILE");
    let blank = |v: &String| v.trim().is_empty();
    let value = src.var(name).filter(|v| !blank(v));
    let path = src.var(&file_var).filter(|v| !blank(v));
    match (value, path) {
        (None, None) => Ok(None),
        (Some(_), Some(_)) => Err(Problem::Ditolak {
            var: name.into(),
            alasan: "set the value or its _FILE variable, not both",
        }),
        (Some(v), None) => {
            let v = v.trim_end_matches(['\r', '\n']);
            if is_placeholder(v) {
                return Err(placeholder(name));
            }
            Ok(Some(SecretString::from(v.to_string())))
        }
        (None, Some(path)) => match src.read_file(path.trim()) {
            Ok(content) => {
                let content = content.trim_end_matches(['\r', '\n']);
                if content.trim().is_empty() {
                    Err(Problem::SecretEmpty(file_var))
                } else if is_placeholder(content) {
                    Err(placeholder(&file_var))
                } else {
                    Ok(Some(SecretString::from(content.to_string())))
                }
            }
            Err(_) => Err(Problem::SecretUnreadable(file_var)),
        },
    }
}

fn is_placeholder(value: &str) -> bool {
    value.trim_start().starts_with(PLACEHOLDER_PREFIX)
}

fn placeholder(var: &str) -> Problem {
    Problem::Ditolak {
        var: var.into(),
        alasan: "still holds a template placeholder (GANTI-...); generate a real value (scripts/dev-env.sh gen)",
    }
}

impl PostgresConfig {
    /// Password of the one database account.
    pub fn password(&self) -> &str {
        self.password.expose_secret()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Fake {
        vars: HashMap<String, String>,
        files: HashMap<String, String>,
    }

    impl Fake {
        fn set(mut self, k: &str, v: &str) -> Self {
            self.vars.insert(k.into(), v.into());
            self
        }
        fn file(mut self, path: &str, content: &str) -> Self {
            self.files.insert(path.into(), content.into());
            self
        }
        fn unset(mut self, k: &str) -> Self {
            self.vars.remove(k);
            self
        }
    }

    impl Source for Fake {
        fn var(&self, name: &str) -> Option<String> {
            self.vars.get(name).cloned()
        }
        fn read_file(&self, path: &str) -> io::Result<String> {
            self.files
                .get(path)
                .cloned()
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such file"))
        }
    }

    /// A complete, valid environment for the webserver. Secrets arrive by value, except the Redis
    /// password, which still arrives as `_FILE` (the fallback form). Secret values are obviously fake.
    fn webserver_ok() -> Fake {
        let mut f = Fake::default()
            .set(ENV, "dev")
            .set(TOKEN_ISSUER, "https://poolrouter.example.test")
            .set(UI_ORIGIN, "https://ui.example.test")
            .set("POOLROUTER_DB_HOST", "postgres")
            .set("POOLROUTER_DB_PORT", "5432")
            .set("POOLROUTER_DB_NAME", "poolrouter")
            .set("POOLROUTER_DB_SSLMODE", "disable")
            .set("POOLROUTER_REDIS_HOST", "redis")
            .set("POOLROUTER_REDIS_PORT", "6379")
            .set(
                "POOLROUTER_REDIS_PASSWORD_FILE",
                "/run/secrets/redis_password",
            )
            .file("/run/secrets/redis_password", "fake-redis\n")
            .set("POOLROUTER_RABBITMQ_HOST", "rabbitmq")
            .set("POOLROUTER_RABBITMQ_PORT", "5672")
            .set("POOLROUTER_RABBITMQ_VHOST", "/")
            .set("POOLROUTER_RABBITMQ_USER", "poolrouter")
            .set("POOLROUTER_RABBITMQ_PASSWORD", "fake-rabbit");
        f = f.set(DB_USER, "poolrouter").set(DB_PASSWORD, "fake-db");
        for name in [KEK, JWT, NIK_HMAC, IDEMPOTENCY_HMAC] {
            f = f.set(name, "fake-secret");
        }
        f
    }

    fn controller_ok() -> Fake {
        webserver_ok()
            .unset(NIK_HMAC)
            .unset(TOKEN_ISSUER)
            .unset(UI_ORIGIN)
    }

    fn worker_ok() -> Fake {
        webserver_ok().unset(TOKEN_ISSUER).unset(UI_ORIGIN)
    }

    fn problems(res: Result<Config, ConfigError>) -> Vec<Problem> {
        res.expect_err("config must be rejected").problems
    }

    #[test]
    fn valid_webserver_config_loads() {
        let cfg = Config::load(Component::Webserver, &webserver_ok()).expect("valid");
        assert_eq!(cfg.env, Environment::Dev);
        assert_eq!(cfg.postgres.port, 5432);
        assert_eq!(cfg.postgres.user, "poolrouter");
        assert_eq!(cfg.postgres.password(), "fake-db");
        // by value
        assert_eq!(
            cfg.rabbitmq.as_ref().unwrap().password.expose_secret(),
            "fake-rabbit"
        );
        // by `_FILE`: the trailing newline of a secret file is not part of the secret
        assert_eq!(
            cfg.redis.as_ref().unwrap().password.expose_secret(),
            "fake-redis"
        );
        assert!(cfg.secrets.contains_key(KEK));
        assert!(cfg.bootstrap_admin.is_none());
    }

    #[test]
    fn prometheus_url_opsional_dan_kosong_berarti_tidak_ada() {
        let cfg = Config::load(Component::Webserver, &webserver_ok()).expect("valid");
        assert_eq!(cfg.prometheus_url, None, "tidak diisi");

        let src = webserver_ok().set("POOLROUTER_PROMETHEUS_URL", "   ");
        let cfg = Config::load(Component::Webserver, &src).expect("valid");
        assert_eq!(cfg.prometheus_url, None, "kosong sama dengan tidak diisi");

        let src = webserver_ok().set("POOLROUTER_PROMETHEUS_URL", " http://prometheus:9090 ");
        let cfg = Config::load(Component::Webserver, &src).expect("valid");
        assert_eq!(
            cfg.prometheus_url.as_deref(),
            Some("http://prometheus:9090")
        );
    }

    #[test]
    fn mfa_wajib_yang_sudah_dihapus_ditolak_di_semua_lingkungan_dan_komponen() {
        // ADR-0011: any non-empty value refuses startup, `false` included, in every environment
        // and component, and the message says why.
        for nilai in ["true", "false", "1", "ya", "apa-saja"] {
            for env in ["dev", "ci", "staging", "poc", "prod"] {
                let src = webserver_ok()
                    .set(ENV, env)
                    .set("POOLROUTER_MFA_WAJIB", nilai);
                let masalah = problems(Config::load(Component::Webserver, &src));
                let teks = masalah.iter().map(ToString::to_string).collect::<String>();
                assert!(
                    teks.contains("POOLROUTER_MFA_WAJIB was removed") && teks.contains("ADR-0011"),
                    "{env}/{nilai}: {teks}"
                );
                // The value is never echoed.
                if nilai == "apa-saja" {
                    assert!(!teks.contains(nilai));
                }
            }
        }
        let src = webserver_ok().set("POOLROUTER_MFA_WAJIB", "true");
        assert!(Config::load(Component::Cli, &src).is_err());
    }

    #[test]
    fn mfa_wajib_kosong_atau_tidak_diisi_tidak_masalah() {
        assert!(Config::load(Component::Webserver, &webserver_ok()).is_ok());
        let src = webserver_ok().set("POOLROUTER_MFA_WAJIB", "  ");
        assert!(Config::load(Component::Webserver, &src).is_ok());
    }

    #[test]
    fn login_password_bawaan_semua_dan_nilai_sah_dibaca() {
        let cfg = Config::load(Component::Webserver, &webserver_ok()).expect("valid");
        assert_eq!(cfg.admin_login_password, LoginPassword::Semua);
        let src = webserver_ok().set(ADMIN_LOGIN_PASSWORD, "");
        let cfg = Config::load(Component::Webserver, &src).expect("valid");
        assert_eq!(cfg.admin_login_password, LoginPassword::Semua);
        for (teks, harapan) in [
            ("semua", LoginPassword::Semua),
            ("platform_admin", LoginPassword::PlatformAdmin),
            (" platform_admin ", LoginPassword::PlatformAdmin),
        ] {
            let src = webserver_ok().set(ADMIN_LOGIN_PASSWORD, teks);
            let cfg = Config::load(Component::Webserver, &src).expect("valid");
            assert_eq!(cfg.admin_login_password, harapan, "{teks}");
        }
    }

    /// A webserver environment with SSO on: issuer, client id and a client secret by value.
    fn sso_ok() -> Fake {
        webserver_ok()
            .set(OIDC_ISSUER, "https://sso.example.test/")
            .set(OIDC_CLIENT_ID, "poolrouter-admin")
            .set(OIDC_CLIENT_SECRET, "fake-client-secret")
    }

    fn sso(src: &Fake) -> OidcConfig {
        Config::load(Component::Webserver, src)
            .expect("valid")
            .oidc
            .expect("sso on")
    }

    fn pem_kunci() -> String {
        // Fake body; the label is split so a secret scanner does not read the fixture as a key.
        concat!(
            "-----BEGIN ",
            "PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAK\n-----END ",
            "PRIVATE KEY-----"
        )
        .to_owned()
    }

    #[test]
    fn login_password_mati_hanya_sah_bila_issuer_oidc_diatur() {
        let src = webserver_ok().set(ADMIN_LOGIN_PASSWORD, "mati");
        let masalah = problems(Config::load(Component::Webserver, &src));
        assert_eq!(masalah.len(), 1);
        assert!(
            masalah[0].to_string().contains(OIDC_ISSUER),
            "{}",
            masalah[0]
        );
        // An empty issuer is "SSO off", so `mati` stays refused.
        let src = webserver_ok()
            .set(ADMIN_LOGIN_PASSWORD, "mati")
            .set(OIDC_ISSUER, "  ");
        assert!(Config::load(Component::Webserver, &src).is_err());
        // With the issuer set it loads.
        let src = sso_ok().set(ADMIN_LOGIN_PASSWORD, "mati");
        let cfg = Config::load(Component::Webserver, &src).expect("mati with issuer");
        assert_eq!(cfg.admin_login_password, LoginPassword::Mati);
        for mode in ["semua", "platform_admin"] {
            let src = sso_ok().set(ADMIN_LOGIN_PASSWORD, mode);
            assert!(Config::load(Component::Webserver, &src).is_ok(), "{mode}");
        }
    }

    #[test]
    fn sso_mati_bawaan_dan_kosong_berarti_mati() {
        let cfg = Config::load(Component::Webserver, &webserver_ok()).expect("valid");
        assert!(cfg.oidc.is_none() && cfg.oidc_issuer.is_none());
        // Empty issuer: off, even if a stale client secret and id are still in the environment.
        let src = sso_ok().set(OIDC_ISSUER, "");
        let cfg = Config::load(Component::Webserver, &src).expect("valid");
        assert!(cfg.oidc.is_none() && cfg.oidc_issuer.is_none());
    }

    #[test]
    fn sso_aktif_membaca_bawaan() {
        let cfg = Config::load(Component::Webserver, &sso_ok()).expect("valid");
        assert_eq!(
            cfg.oidc_issuer.as_deref(),
            Some("https://sso.example.test/")
        );
        let o = cfg.oidc.expect("sso on");
        // The trailing slash is part of the issuer: `iss` is compared to it byte for byte.
        assert_eq!(o.issuer, "https://sso.example.test/");
        assert_eq!(o.client_id, "poolrouter-admin");
        assert_eq!(o.metode_auth, MetodeAuthKlien::SecretPost);
        assert_eq!(
            o.client_secret.unwrap().expose_secret(),
            "fake-client-secret"
        );
        assert!(o.client_key.is_none() && o.client_key_id.is_none());
        assert_eq!(o.scope, "openid");
        assert_eq!(o.subject_claim, "sub");
        assert_eq!(o.algs, vec![AlgIdToken::Rs256]);
        assert!(o.mfa_claim.is_none() && o.ca_pem.is_none());
    }

    #[test]
    fn issuer_wajib_https_kecuali_http_di_dev_dan_ci() {
        for env in ["dev", "ci"] {
            let src = sso_ok()
                .set(ENV, env)
                .set(OIDC_ISSUER, "http://mock-oidc:18082/default");
            assert!(Config::load(Component::Webserver, &src).is_ok(), "{env}");
        }
        for env in ["staging", "poc", "prod"] {
            let src = sso_ok()
                .set(ENV, env)
                .set(OIDC_ISSUER, "http://sso.example.test");
            assert_eq!(
                problems(Config::load(Component::Webserver, &src)),
                vec![Problem::Invalid(OIDC_ISSUER.into())],
                "{env}"
            );
            let src = sso_ok().set(ENV, env);
            assert!(
                Config::load(Component::Webserver, &src).is_ok(),
                "{env} https"
            );
        }
    }

    #[test]
    fn issuer_yang_bukan_url_issuer_ditolak_tanpa_menyebut_nilainya() {
        let panjang = format!("https://sso.example.test/{}", "a".repeat(600));
        for salah in [
            "sso.example.test",
            "ftp://sso.example.test",
            "https://",
            "https://user:pw@sso.example.test",
            "https://sso.example.test/?x=1",
            "https://sso.example.test/#frag",
            "https://sso example.test",
            panjang.as_str(),
        ] {
            let src = sso_ok().set(OIDC_ISSUER, salah);
            let err = Config::load(Component::Webserver, &src).unwrap_err();
            assert_eq!(
                err.problems,
                vec![Problem::Invalid(OIDC_ISSUER.into())],
                "{salah}"
            );
            assert!(!err.to_string().contains("user:pw"));
        }
    }

    #[test]
    fn sso_aktif_butuh_client_id_dan_secret_menurut_metode() {
        let src = sso_ok().unset(OIDC_CLIENT_ID);
        assert_eq!(
            problems(Config::load(Component::Webserver, &src)),
            vec![Problem::Missing(OIDC_CLIENT_ID.into())]
        );
        for metode in ["client_secret_post", "client_secret_basic"] {
            let src = sso_ok()
                .set(OIDC_AUTH_METHOD, metode)
                .unset(OIDC_CLIENT_SECRET);
            assert_eq!(
                problems(Config::load(Component::Webserver, &src)),
                vec![Problem::Missing(OIDC_CLIENT_SECRET.into())],
                "{metode}"
            );
        }
        let src = sso_ok().set(OIDC_AUTH_METHOD, "client_secret_basic");
        assert_eq!(sso(&src).metode_auth, MetodeAuthKlien::SecretBasic);
    }

    #[test]
    fn client_secret_value_first_file_fallback_and_never_both() {
        let src = sso_ok()
            .unset(OIDC_CLIENT_SECRET)
            .set("POOLROUTER_OIDC_CLIENT_SECRET_FILE", "/run/secrets/oidc")
            .file("/run/secrets/oidc", "fake-from-file\r\n");
        assert_eq!(
            sso(&src).client_secret.unwrap().expose_secret(),
            "fake-from-file"
        );

        let src = sso_ok()
            .set("POOLROUTER_OIDC_CLIENT_SECRET_FILE", "/run/secrets/oidc")
            .file("/run/secrets/oidc", "leaked-file-content");
        let err = Config::load(Component::Webserver, &src).unwrap_err();
        assert!(matches!(
            err.problems.as_slice(),
            [Problem::Ditolak { var, .. }] if var == OIDC_CLIENT_SECRET
        ));
        assert!(!err.to_string().contains("leaked") && !err.to_string().contains("fake-client"));

        let src = sso_ok().set(OIDC_CLIENT_SECRET, "GANTI-DI-HOST-TARGET");
        let err = Config::load(Component::Webserver, &src).unwrap_err();
        assert!(matches!(
            err.problems.as_slice(),
            [Problem::Ditolak { var, .. }] if var == OIDC_CLIENT_SECRET
        ));
    }

    #[test]
    fn private_key_jwt_memakai_kunci_pem_atau_base64_dan_tanpa_secret() {
        use base64::Engine as _;
        let b64 = base64::engine::general_purpose::STANDARD.encode(pem_kunci());
        for nilai in [pem_kunci(), b64] {
            let src = webserver_ok()
                .set(OIDC_ISSUER, "https://sso.example.test/")
                .set(OIDC_CLIENT_ID, "poolrouter-admin")
                .set(OIDC_AUTH_METHOD, "private_key_jwt")
                .set(OIDC_CLIENT_KEY, &nilai)
                .set(OIDC_CLIENT_KEY_ID, "kid-1");
            let o = sso(&src);
            assert_eq!(o.metode_auth, MetodeAuthKlien::PrivateKeyJwt);
            assert_eq!(o.client_key.unwrap().expose_secret(), pem_kunci());
            assert_eq!(o.client_key_id.as_deref(), Some("kid-1"));
            assert!(o.client_secret.is_none());
        }
        // No key, no start; a bad key is named, never echoed.
        let base = webserver_ok()
            .set(OIDC_ISSUER, "https://sso.example.test/")
            .set(OIDC_CLIENT_ID, "poolrouter-admin")
            .set(OIDC_AUTH_METHOD, "private_key_jwt");
        assert_eq!(
            problems(Config::load(Component::Webserver, &base)),
            vec![Problem::Missing(OIDC_CLIENT_KEY.into())]
        );
        let src = base.set(OIDC_CLIENT_KEY, "bukan-pem-rahasia-xyz");
        let err = Config::load(Component::Webserver, &src).unwrap_err();
        assert_eq!(err.problems, vec![Problem::Invalid(OIDC_CLIENT_KEY.into())]);
        assert!(!err.to_string().contains("rahasia-xyz"));
    }

    #[test]
    fn metode_auth_tak_dikenal_ditolak() {
        let src = sso_ok().set(OIDC_AUTH_METHOD, "tls_client_auth");
        let err = Config::load(Component::Webserver, &src).unwrap_err();
        assert_eq!(
            err.problems,
            vec![Problem::Invalid(OIDC_AUTH_METHOD.into())]
        );
        assert!(!err.to_string().contains("tls_client_auth"));
        let src = sso_ok().set(OIDC_AUTH_METHOD, " ");
        assert_eq!(sso(&src).metode_auth, MetodeAuthKlien::SecretPost);
    }

    #[test]
    fn scope_dan_klaim_subjek_punya_bawaan_dan_divalidasi() {
        let src = sso_ok()
            .set(OIDC_SCOPE, "openid profile")
            .set(OIDC_SUBJECT_CLAIM, "nip");
        let o = sso(&src);
        assert_eq!(
            (o.scope.as_str(), o.subject_claim.as_str()),
            ("openid profile", "nip")
        );
        // `openid` must be in the scope, or the IdP returns no ID token.
        for salah in ["profile", "openidx", "openid \"x"] {
            let src = sso_ok().set(OIDC_SCOPE, salah);
            assert_eq!(
                problems(Config::load(Component::Webserver, &src)),
                vec![Problem::Invalid(OIDC_SCOPE.into())],
                "{salah}"
            );
        }
        let src = sso_ok().set(OIDC_SUBJECT_CLAIM, "a b");
        assert_eq!(
            problems(Config::load(Component::Webserver, &src)),
            vec![Problem::Invalid(OIDC_SUBJECT_CLAIM.into())]
        );
    }

    #[test]
    fn klaim_subjek_yang_bisa_berubah_ditolak_saat_startup() {
        // The subject is the account key: a claim the user or the IdP admin can edit would let
        // them become another account's subject.
        for berubah in [
            "email",
            "preferred_username",
            "name",
            "nickname",
            "phone_number",
            "Email",
            " email ",
        ] {
            let src = sso_ok().set(OIDC_SUBJECT_CLAIM, berubah);
            let err = Config::load(Component::Webserver, &src).unwrap_err();
            assert_eq!(err.problems.len(), 1, "{berubah}");
            match &err.problems[0] {
                Problem::Ditolak { var, alasan } => {
                    assert_eq!(var, OIDC_SUBJECT_CLAIM, "{berubah}");
                    assert!(alasan.contains("immutable"), "{berubah}: {alasan}");
                }
                other => panic!("{berubah}: {other:?}"),
            }
        }
        // Stable identifiers stay allowed.
        for stabil in ["sub", "oid", "nip", "emails"] {
            let src = sso_ok().set(OIDC_SUBJECT_CLAIM, stabil);
            assert_eq!(sso(&src).subject_claim, stabil);
        }
    }

    #[test]
    fn aturan_klaim_mfa_dibaca_dan_yang_salah_ditolak_tanpa_nilainya() {
        let o = sso(&sso_ok().set(OIDC_MFA_CLAIM, "amr contains otp"));
        assert_eq!(o.mfa_claim.expect("rule").klaim(), "amr");
        let src = sso_ok().set(OIDC_MFA_CLAIM, "amr maybe otp-rahasia");
        let err = Config::load(Component::Webserver, &src).unwrap_err();
        assert_eq!(err.problems, vec![Problem::Invalid(OIDC_MFA_CLAIM.into())]);
        assert!(!err.to_string().contains("rahasia"));
        // Empty means "never trust the IdP's second factor".
        assert!(sso(&sso_ok().set(OIDC_MFA_CLAIM, "")).mfa_claim.is_none());
    }

    #[test]
    fn daftar_alg_id_token_bawaan_rs256_dan_hanya_rs256_es256() {
        assert_eq!(
            sso(&sso_ok().set(OIDC_ID_TOKEN_ALGS, "RS256, ES256")).algs,
            vec![AlgIdToken::Rs256, AlgIdToken::Es256]
        );
        assert_eq!(
            sso(&sso_ok().set(OIDC_ID_TOKEN_ALGS, "ES256,ES256")).algs,
            vec![AlgIdToken::Es256]
        );
        for salah in ["HS256", "none", "RS256,", "rs256", "RS256 ES256"] {
            let src = sso_ok().set(OIDC_ID_TOKEN_ALGS, salah);
            assert_eq!(
                problems(Config::load(Component::Webserver, &src)),
                vec![Problem::Invalid(OIDC_ID_TOKEN_ALGS.into())],
                "{salah}"
            );
        }
    }

    #[test]
    fn berkas_ca_dibaca_dan_harus_berisi_sertifikat() {
        let pem = "-----BEGIN CERTIFICATE-----\nMIIBFAKE\n-----END CERTIFICATE-----\n";
        let src = sso_ok()
            .set(OIDC_CA_FILE, "/etc/poolrouter/ca.pem")
            .file("/etc/poolrouter/ca.pem", pem);
        assert_eq!(sso(&src).ca_pem.as_deref(), Some(pem));
        let src = sso_ok().set(OIDC_CA_FILE, "/nope");
        let err = Config::load(Component::Webserver, &src).unwrap_err();
        assert_eq!(
            err.problems,
            vec![Problem::SecretUnreadable(OIDC_CA_FILE.into())]
        );
        assert!(!err.to_string().contains("/nope"));
        let src = sso_ok()
            .set(OIDC_CA_FILE, "/etc/poolrouter/ca.pem")
            .file("/etc/poolrouter/ca.pem", "bukan sertifikat");
        assert_eq!(
            problems(Config::load(Component::Webserver, &src)),
            vec![Problem::Invalid(OIDC_CA_FILE.into())]
        );
    }

    #[test]
    fn secret_klien_oidc_ditolak_di_luar_webserver_dalam_dua_bentuk() {
        let cli = || {
            Fake::default()
                .set(ENV, "dev")
                .set("POOLROUTER_DB_HOST", "postgres")
                .set("POOLROUTER_DB_PORT", "5432")
                .set("POOLROUTER_DB_NAME", "poolrouter")
                .set("POOLROUTER_DB_SSLMODE", "disable")
                .set(DB_USER, "poolrouter")
                .set(DB_PASSWORD, "fake-db")
        };
        let kunci_file = "POOLROUTER_OIDC_CLIENT_KEY_FILE";
        let secret_file = "POOLROUTER_OIDC_CLIENT_SECRET_FILE";
        let cases: [(&str, &str, Component, Fake); 6] = [
            (
                "secret controller",
                OIDC_CLIENT_SECRET,
                Component::Controller,
                controller_ok().set(OIDC_CLIENT_SECRET, "fake-client-secret"),
            ),
            (
                "secret worker",
                OIDC_CLIENT_SECRET,
                Component::Worker,
                worker_ok().set(OIDC_CLIENT_SECRET, "fake-client-secret"),
            ),
            (
                "secret file cli",
                secret_file,
                Component::Cli,
                cli().set(secret_file, "/run/secrets/x"),
            ),
            (
                "key cli",
                OIDC_CLIENT_KEY,
                Component::Cli,
                cli().set(OIDC_CLIENT_KEY, "fake-key"),
            ),
            (
                "key file worker",
                kunci_file,
                Component::Worker,
                worker_ok().set(kunci_file, "/run/secrets/k"),
            ),
            (
                "secret migrate",
                OIDC_CLIENT_SECRET,
                Component::Migrate,
                migrate_base().set(OIDC_CLIENT_SECRET, "fake-client-secret"),
            ),
        ];
        for (nama, var, component, src) in cases {
            let err = Config::load(component, &src).expect_err(nama);
            assert_eq!(
                err.problems,
                vec![Problem::NotAllowed(var.into())],
                "{nama}"
            );
            assert!(!err.to_string().contains("fake-"), "{nama}");
        }
        // Empty means unset: compose passes empty values to the components that never use them.
        let src = worker_ok()
            .set(OIDC_CLIENT_SECRET, "")
            .set(OIDC_CLIENT_KEY, " ");
        assert!(Config::load(Component::Worker, &src).is_ok());
    }

    #[test]
    fn cli_membaca_issuer_saja_dan_menolak_issuer_yang_salah() {
        let cli = |issuer: &str| {
            Fake::default()
                .set(ENV, "prod")
                .set("POOLROUTER_DB_HOST", "postgres")
                .set("POOLROUTER_DB_PORT", "5432")
                .set("POOLROUTER_DB_NAME", "poolrouter")
                .set("POOLROUTER_DB_SSLMODE", "disable")
                .set(DB_USER, "poolrouter")
                .set(DB_PASSWORD, "fake-db")
                .set(OIDC_ISSUER, issuer)
        };
        let cfg = Config::load(Component::Cli, &cli("https://sso.example.test/")).expect("cli");
        assert_eq!(
            cfg.oidc_issuer.as_deref(),
            Some("https://sso.example.test/")
        );
        // No client id, secret or key is needed to name the issuer of a link.
        assert!(cfg.oidc.is_none());
        let cfg = Config::load(Component::Cli, &cli("")).expect("cli");
        assert!(cfg.oidc_issuer.is_none());
        assert_eq!(
            problems(Config::load(
                Component::Cli,
                &cli("http://sso.example.test")
            )),
            vec![Problem::Invalid(OIDC_ISSUER.into())]
        );
        // Controller, worker and migrate never read it.
        let src = worker_ok().set(OIDC_ISSUER, "bukan-url");
        assert!(Config::load(Component::Worker, &src).is_ok());
    }

    #[test]
    fn debug_config_oidc_tidak_menampilkan_secret_atau_kunci() {
        let src = sso_ok().set(OIDC_CLIENT_SECRET, "fake-client-secret-xyz");
        let dump = format!("{:?}", Config::load(Component::Webserver, &src).unwrap());
        assert!(!dump.contains("fake-client-secret-xyz"), "{dump}");
        let src = webserver_ok()
            .set(OIDC_ISSUER, "https://sso.example.test/")
            .set(OIDC_CLIENT_ID, "poolrouter-admin")
            .set(OIDC_AUTH_METHOD, "private_key_jwt")
            .set(OIDC_CLIENT_KEY, &pem_kunci());
        let dump = format!("{:?}", Config::load(Component::Webserver, &src).unwrap());
        assert!(!dump.contains("MC4CAQAw"), "{dump}");
    }

    #[test]
    fn login_password_tak_dikenal_ditolak_tanpa_menyebut_nilainya() {
        let src = webserver_ok().set(ADMIN_LOGIN_PASSWORD, "rahasia-salah-ketik");
        let masalah = problems(Config::load(Component::Webserver, &src));
        assert_eq!(masalah, vec![Problem::Invalid(ADMIN_LOGIN_PASSWORD.into())]);
        assert!(!masalah[0].to_string().contains("rahasia-salah-ketik"));
    }

    #[test]
    fn missing_required_variable_names_it_without_a_value() {
        let src = webserver_ok().unset("POOLROUTER_DB_HOST");
        let err = Config::load(Component::Webserver, &src).unwrap_err();
        assert_eq!(
            err.problems,
            vec![Problem::Missing("POOLROUTER_DB_HOST".into())]
        );
        let msg = err.to_string();
        assert!(msg.contains("POOLROUTER_DB_HOST"));
        assert!(!msg.contains("fake-"));
    }

    #[test]
    fn missing_secret_is_reported_by_its_value_variable_name() {
        let src = webserver_ok().unset(KEK);
        assert_eq!(
            problems(Config::load(Component::Webserver, &src)),
            vec![Problem::Missing(KEK.into())]
        );
    }

    #[test]
    fn blank_value_counts_as_unset_and_falls_back_to_the_file() {
        let src = webserver_ok().set(KEK, "  \n");
        assert_eq!(
            problems(Config::load(Component::Webserver, &src)),
            vec![Problem::Missing(KEK.into())]
        );
        let src = webserver_ok()
            .set(KEK, "")
            .set("POOLROUTER_KEK_FILE", "/run/secrets/kek")
            .file("/run/secrets/kek", "fake-from-file\n");
        let cfg = Config::load(Component::Webserver, &src).expect("valid");
        assert_eq!(cfg.secrets[KEK].expose_secret(), "fake-from-file");
    }

    #[test]
    fn a_file_secret_loads_when_no_value_is_set() {
        let src = webserver_ok()
            .unset(KEK)
            .set("POOLROUTER_KEK_FILE", "/run/secrets/kek")
            .file("/run/secrets/kek", "fake-kek-file\n");
        let cfg = Config::load(Component::Webserver, &src).expect("valid");
        assert_eq!(cfg.secrets[KEK].expose_secret(), "fake-kek-file");
    }

    #[test]
    fn value_and_file_for_the_same_secret_is_refused_without_echoing_either() {
        let src = webserver_ok()
            .set("POOLROUTER_KEK_FILE", "/run/secrets/leaked-path")
            .file("/run/secrets/leaked-path", "leaked-file-content");
        let err = Config::load(Component::Webserver, &src).unwrap_err();
        assert_eq!(
            err.problems,
            vec![Problem::Ditolak {
                var: KEK.into(),
                alasan: "set the value or its _FILE variable, not both",
            }]
        );
        let msg = err.to_string();
        assert!(msg.contains(KEK));
        assert!(!msg.contains("fake-secret") && !msg.contains("leaked"));
    }

    #[test]
    fn trailing_crlf_is_trimmed_the_same_way_in_both_forms() {
        for suffix in ["", "\n", "\r\n", "\n\n"] {
            let by_value = webserver_ok().set(IDEMPOTENCY_HMAC, &format!("hmac-key{suffix}"));
            let by_file = webserver_ok()
                .unset(IDEMPOTENCY_HMAC)
                .set("POOLROUTER_IDEMPOTENCY_HMAC_KEY_FILE", "/run/secrets/hmac")
                .file("/run/secrets/hmac", &format!("hmac-key{suffix}"));
            let a = Config::load(Component::Webserver, &by_value).expect("by value");
            let b = Config::load(Component::Webserver, &by_file).expect("by file");
            assert_eq!(a.secrets[IDEMPOTENCY_HMAC].expose_secret(), "hmac-key");
            assert_eq!(
                a.secrets[IDEMPOTENCY_HMAC].expose_secret(),
                b.secrets[IDEMPOTENCY_HMAC].expose_secret()
            );
        }
        // only trailing CR and LF go; spaces and inner newlines stay
        let src = webserver_ok().set(KEK, " a b\nc \r\n");
        let cfg = Config::load(Component::Webserver, &src).expect("valid");
        assert_eq!(cfg.secrets[KEK].expose_secret(), " a b\nc ");
    }

    #[test]
    fn empty_secret_file_counts_as_missing() {
        let src = webserver_ok()
            .unset(KEK)
            .set("POOLROUTER_KEK_FILE", "/run/secrets/poolrouter_kek")
            .file("/run/secrets/poolrouter_kek", "\n");
        assert_eq!(
            problems(Config::load(Component::Webserver, &src)),
            vec![Problem::SecretEmpty("POOLROUTER_KEK_FILE".into())]
        );
    }

    #[test]
    fn unreadable_secret_file_is_rejected_by_variable_name() {
        let src = webserver_ok().set("POOLROUTER_REDIS_PASSWORD_FILE", "/nope");
        let err = Config::load(Component::Webserver, &src).unwrap_err();
        assert_eq!(
            err.problems,
            vec![Problem::SecretUnreadable(
                "POOLROUTER_REDIS_PASSWORD_FILE".into()
            )]
        );
        assert!(!err.to_string().contains("/nope"));
    }

    #[test]
    fn invalid_port_and_env_do_not_echo_the_value() {
        let src = webserver_ok()
            .set("POOLROUTER_DB_PORT", "not-a-port")
            .set(ENV, "production");
        let err = Config::load(Component::Webserver, &src).unwrap_err();
        assert!(
            err.problems
                .contains(&Problem::Invalid("POOLROUTER_DB_PORT".into()))
        );
        assert!(err.problems.contains(&Problem::Invalid(ENV.into())));
        assert!(!err.to_string().contains("not-a-port"));
    }

    #[test]
    fn worker_needs_only_its_own_secrets() {
        // Webserver-only variables are not needed.
        let src = webserver_ok()
            .unset(TOKEN_ISSUER)
            .unset(UI_ORIGIN)
            .unset(JWT)
            .unset(NIK_HMAC)
            .unset(IDEMPOTENCY_HMAC);
        let cfg = Config::load(Component::Worker, &src).expect("worker config");
        assert_eq!(cfg.postgres.user, "poolrouter");
        assert_eq!(cfg.secrets.len(), 1);
    }

    fn migrate_base() -> Fake {
        Fake::default()
            .set(ENV, "ci")
            .set("POOLROUTER_DB_HOST", "postgres")
            .set("POOLROUTER_DB_PORT", "5432")
            .set("POOLROUTER_DB_NAME", "poolrouter")
            .set("POOLROUTER_DB_SSLMODE", "disable")
            .set(DB_USER, "poolrouter")
            .set(DB_PASSWORD, "fake-db")
    }

    #[test]
    fn migrate_uses_the_one_account() {
        let cfg = Config::load(Component::Migrate, &migrate_base()).expect("migrate config");
        assert!(cfg.redis.is_none() && cfg.rabbitmq.is_none());
        assert_eq!(cfg.postgres.user, "poolrouter");
        assert_eq!(cfg.postgres.password(), "fake-db");
        assert!(cfg.bootstrap_admin.is_none());
    }

    #[test]
    fn the_database_password_follows_the_secret_rules_in_every_component() {
        for (nama, component, dasar) in [
            ("webserver", Component::Webserver, webserver_ok()),
            ("controller", Component::Controller, controller_ok()),
            ("worker", Component::Worker, worker_ok()),
            ("migrate", Component::Migrate, migrate_base()),
        ] {
            // `_FILE` is the fallback form; the trailing newline of the file is not part of the secret
            let src = dasar
                .unset(DB_PASSWORD)
                .set("POOLROUTER_DB_PASSWORD_FILE", "/run/secrets/db")
                .file("/run/secrets/db", "fake-file-db\n");
            let cfg = Config::load(component, &src).expect(nama);
            assert_eq!(cfg.postgres.password(), "fake-file-db", "{nama}");
        }
        // both forms at once, a template placeholder and a missing value are refused, naming the variable only
        let both = migrate_base()
            .set("POOLROUTER_DB_PASSWORD_FILE", "/run/secrets/db")
            .file("/run/secrets/db", "fake-file-db");
        let err = Config::load(Component::Migrate, &both).expect_err("both forms");
        assert_eq!(
            err.problems,
            vec![Problem::Ditolak {
                var: DB_PASSWORD.into(),
                alasan: "set the value or its _FILE variable, not both",
            }]
        );
        let placeholder = migrate_base().set(DB_PASSWORD, "GANTI-DI-HOST-TARGET");
        let err = Config::load(Component::Migrate, &placeholder).expect_err("placeholder");
        assert!(
            matches!(err.problems.as_slice(), [Problem::Ditolak { var, .. }] if var == DB_PASSWORD)
        );
        assert!(!err.to_string().contains("GANTI-DI-HOST-TARGET"));
        let err =
            Config::load(Component::Worker, &worker_ok().unset(DB_PASSWORD)).expect_err("missing");
        assert_eq!(err.problems, vec![Problem::Missing(DB_PASSWORD.into())]);
    }

    #[test]
    fn the_database_user_is_required_in_every_component() {
        for (nama, component, dasar) in [
            ("webserver", Component::Webserver, webserver_ok()),
            ("controller", Component::Controller, controller_ok()),
            ("worker", Component::Worker, worker_ok()),
            ("migrate", Component::Migrate, migrate_base()),
        ] {
            let err = Config::load(component, &dasar.unset(DB_USER)).expect_err(nama);
            assert_eq!(
                err.problems,
                vec![Problem::Missing(DB_USER.into())],
                "{nama}"
            );
        }
    }

    #[test]
    fn seed_password_only_for_cli_in_dev_or_ci_in_either_form() {
        let base = |env: &str| {
            Fake::default()
                .set(ENV, env)
                .set("POOLROUTER_DB_HOST", "postgres")
                .set("POOLROUTER_DB_PORT", "5432")
                .set("POOLROUTER_DB_NAME", "poolrouter")
                .set("POOLROUTER_DB_SSLMODE", "disable")
                .set(DB_USER, "poolrouter")
                .set(DB_PASSWORD, "fake-db")
        };
        let by_value = |env: &str| base(env).set("POOLROUTER_SEED_PASSWORD", "fake-seed");
        let by_file = |env: &str| {
            base(env)
                .set("POOLROUTER_SEED_PASSWORD_FILE", "/run/secrets/seed")
                .file("/run/secrets/seed", "fake-seed")
        };
        let makers: [&dyn Fn(&str) -> Fake; 2] = [&by_value, &by_file];
        for make in makers {
            let cfg = Config::load(Component::Cli, &make("dev")).expect("dev cli");
            assert_eq!(cfg.seed_password.unwrap().expose_secret(), "fake-seed");
            assert!(Config::load(Component::Cli, &make("ci")).is_ok());
        }
        assert_eq!(
            problems(Config::load(Component::Cli, &by_value("prod"))),
            vec![Problem::NotAllowed("POOLROUTER_SEED_PASSWORD".into())]
        );
        assert_eq!(
            problems(Config::load(Component::Cli, &by_file("prod"))),
            vec![Problem::NotAllowed("POOLROUTER_SEED_PASSWORD_FILE".into())]
        );
        // a component other than the CLI refuses it even in dev: the dev webserver must not hold it
        let src = webserver_ok().set("POOLROUTER_SEED_PASSWORD", "fake-seed");
        assert_eq!(
            problems(Config::load(Component::Webserver, &src)),
            vec![Problem::NotAllowed("POOLROUTER_SEED_PASSWORD".into())]
        );
        // both forms in dev: refused as a pair, not silently resolved
        let both = by_value("dev")
            .set("POOLROUTER_SEED_PASSWORD_FILE", "/run/secrets/seed")
            .file("/run/secrets/seed", "fake-seed");
        assert!(matches!(
            problems(Config::load(Component::Cli, &both)).as_slice(),
            [Problem::Ditolak { var, .. }] if var == "POOLROUTER_SEED_PASSWORD"
        ));
    }

    const BOOT_USER: &str = "POOLROUTER_BOOTSTRAP_ADMIN_USERNAME";
    const BOOT_PASS: &str = "POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD";
    const BOOT_STRONG: &str = "nilai-uji-sintetis-qx-01";

    #[test]
    fn bootstrap_admin_pair_loads_for_migrate_only() {
        let src = migrate_base()
            .set(BOOT_USER, " admin-pertama ")
            .set(BOOT_PASS, &format!("{BOOT_STRONG}\r\n"));
        let cfg = Config::load(Component::Migrate, &src).expect("valid");
        let admin = cfg.bootstrap_admin.expect("pair set");
        assert_eq!(admin.username, "admin-pertama");
        assert_eq!(admin.password.expose_secret(), BOOT_STRONG);

        // empty or unset means no bootstrap (dev.env leaves both empty)
        let src = migrate_base().set(BOOT_USER, "").set(BOOT_PASS, "");
        let cfg = Config::load(Component::Migrate, &src).unwrap();
        assert!(cfg.bootstrap_admin.is_none());

        // the other components refuse the pair outright (least privilege): the runtime never holds it
        let src = webserver_ok()
            .set(BOOT_USER, "admin-pertama")
            .set(BOOT_PASS, BOOT_STRONG);
        let err = Config::load(Component::Webserver, &src).unwrap_err();
        assert_eq!(
            err.problems,
            vec![
                Problem::NotAllowed(BOOT_USER.into()),
                Problem::NotAllowed(BOOT_PASS.into())
            ]
        );
        assert!(!err.to_string().contains(BOOT_STRONG));
    }

    #[test]
    fn bootstrap_admin_is_refused_outside_migrate_in_every_form() {
        let boot_file = "POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD_FILE";
        let cli = || {
            Fake::default()
                .set(ENV, "dev")
                .set("POOLROUTER_DB_HOST", "postgres")
                .set("POOLROUTER_DB_PORT", "5432")
                .set("POOLROUTER_DB_NAME", "poolrouter")
                .set("POOLROUTER_DB_SSLMODE", "disable")
                .set(DB_USER, "poolrouter")
                .set(DB_PASSWORD, "fake-db")
        };
        let cases: [(&str, &str, Component, Fake); 2] = [
            (
                "boot file",
                boot_file,
                Component::Worker,
                worker_ok().set(boot_file, "/run/secrets/b"),
            ),
            (
                "boot user cli",
                BOOT_USER,
                Component::Cli,
                cli().set(BOOT_USER, "admin-pertama"),
            ),
        ];
        for (nama, var, component, src) in cases {
            let err = Config::load(component, &src).expect_err(nama);
            assert_eq!(
                err.problems,
                vec![Problem::NotAllowed(var.into())],
                "{nama}"
            );
        }
        // empty means unset, and the migrate job itself keeps working
        let src = webserver_ok().set(BOOT_USER, " ").set(BOOT_PASS, "");
        assert!(Config::load(Component::Webserver, &src).is_ok());
        assert!(Config::load(Component::Migrate, &migrate_base()).is_ok());
    }

    #[test]
    fn bootstrap_admin_password_with_env_file_unsafe_characters_is_refused_by_name_only() {
        for bad in [
            "nilai-uji-$sintetis-qx-01",
            "nilai-uji-#sintetis-qx-01",
            "nilai uji sintetis qx 01",
            "nilai-uji-\"sintetis-qx-01",
            "nilai-uji-'sintetis-qx-01",
            "nilai-uji-\tsintetis-qx-01",
        ] {
            let src = migrate_base()
                .set(BOOT_USER, "admin-pertama")
                .set(BOOT_PASS, bad);
            let err = Config::load(Component::Migrate, &src).unwrap_err();
            assert!(
                matches!(err.problems.as_slice(), [Problem::Ditolak { var, .. }] if var == BOOT_PASS),
                "{bad:?}: {:?}",
                err.problems
            );
            assert!(!err.to_string().contains(bad), "{bad:?} echoed");
        }
        // a trailing CR/LF is trimmed first and is not an unsafe character
        let ok = migrate_base()
            .set(BOOT_USER, "admin-pertama")
            .set(BOOT_PASS, &format!("{BOOT_STRONG}\r\n"));
        assert!(Config::load(Component::Migrate, &ok).is_ok());
    }

    #[test]
    fn secret_with_the_public_placeholder_prefix_is_refused_in_both_forms() {
        let by_value = webserver_ok().set(KEK, "GANTI-DI-HOST-TARGET");
        let err = Config::load(Component::Webserver, &by_value).unwrap_err();
        assert!(
            matches!(err.problems.as_slice(), [Problem::Ditolak { var, .. }] if var == KEK),
            "{:?}",
            err.problems
        );
        assert!(!err.to_string().contains("GANTI-DI-HOST-TARGET"));

        let by_file = webserver_ok()
            .unset(JWT)
            .set("POOLROUTER_JWT_SIGNING_KEY_FILE", "/run/secrets/jwt")
            .file("/run/secrets/jwt", "GANTI-LEWAT-DEV-ENV-GEN\r\n");
        let err = Config::load(Component::Webserver, &by_file).unwrap_err();
        assert!(
            matches!(err.problems.as_slice(), [Problem::Ditolak { var, .. }] if var == "POOLROUTER_JWT_SIGNING_KEY_FILE"),
            "{:?}",
            err.problems
        );

        // only the prefix counts; a real value that merely contains the word is fine
        let ok = webserver_ok().set(KEK, "kunci-GANTI-bukan-awalan");
        assert!(Config::load(Component::Webserver, &ok).is_ok());
    }

    #[test]
    fn bootstrap_admin_password_may_come_from_a_file() {
        let src = migrate_base()
            .set(BOOT_USER, "admin-pertama")
            .set(
                "POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD_FILE",
                "/run/secrets/boot",
            )
            .file("/run/secrets/boot", &format!("{BOOT_STRONG}\n"));
        let cfg = Config::load(Component::Migrate, &src).expect("valid");
        let admin = cfg.bootstrap_admin.unwrap();
        assert_eq!(admin.password.expose_secret(), BOOT_STRONG);
    }

    #[test]
    fn bootstrap_admin_half_a_pair_is_refused() {
        let only_user = migrate_base().set(BOOT_USER, "admin-pertama");
        assert_eq!(
            problems(Config::load(Component::Migrate, &only_user)),
            vec![Problem::Ditolak {
                var: BOOT_PASS.into(),
                alasan: "required when POOLROUTER_BOOTSTRAP_ADMIN_USERNAME is set",
            }]
        );
        let only_password = migrate_base().set(BOOT_PASS, BOOT_STRONG);
        let masalah = problems(Config::load(Component::Migrate, &only_password));
        assert_eq!(
            masalah,
            vec![Problem::Ditolak {
                var: BOOT_USER.into(),
                alasan: "required when POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD is set",
            }]
        );
        assert!(!masalah[0].to_string().contains(BOOT_STRONG));
    }

    #[test]
    fn bootstrap_admin_weak_password_or_bad_username_is_refused_without_echo() {
        let weak = migrate_base()
            .set(BOOT_USER, "admin-pertama")
            .set(BOOT_PASS, "pendek-123");
        let err = Config::load(Component::Migrate, &weak).unwrap_err();
        assert_eq!(err.problems, vec![Problem::Invalid(BOOT_PASS.into())]);
        assert!(!err.to_string().contains("pendek-123"));

        let bad_user = migrate_base()
            .set(BOOT_USER, "Admin Pertama")
            .set(BOOT_PASS, BOOT_STRONG);
        let err = Config::load(Component::Migrate, &bad_user).unwrap_err();
        assert_eq!(err.problems, vec![Problem::Invalid(BOOT_USER.into())]);
        assert!(!err.to_string().contains(BOOT_STRONG));
    }

    #[test]
    fn bootstrap_admin_password_in_both_forms_is_refused() {
        let src = migrate_base()
            .set(BOOT_USER, "admin-pertama")
            .set(BOOT_PASS, BOOT_STRONG)
            .set(
                "POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD_FILE",
                "/run/secrets/boot",
            )
            .file("/run/secrets/boot", BOOT_STRONG);
        let err = Config::load(Component::Migrate, &src).unwrap_err();
        assert!(matches!(
            err.problems.as_slice(),
            [Problem::Ditolak { var, .. }] if var == BOOT_PASS
        ));
        assert!(!err.to_string().contains(BOOT_STRONG));
    }

    #[test]
    fn debug_output_never_shows_secrets_in_either_form() {
        // by value (db, rabbit, kek, jwt, hmac) and by `_FILE` (redis) in one config
        let cfg = Config::load(Component::Webserver, &webserver_ok()).unwrap();
        let dump = format!("{cfg:?}");
        for secret in ["fake-db", "fake-secret", "fake-rabbit", "fake-redis"] {
            assert!(!dump.contains(secret), "{secret} leaked into Debug");
        }

        let src = migrate_base()
            .set(BOOT_USER, "admin-pertama")
            .set(BOOT_PASS, BOOT_STRONG);
        let cfg = Config::load(Component::Migrate, &src).unwrap();
        let dump = format!("{cfg:?}");
        assert!(
            dump.contains("admin-pertama"),
            "the username is not a secret"
        );
        assert!(!dump.contains(BOOT_STRONG) && !dump.contains("fake-db"));
    }

    /// Everything the archive lanes need, on top of a valid worker.
    fn arsip_ok() -> Fake {
        worker_ok()
            .set(ARSIP_BUCKET, "poolrouter-arsip-uji")
            .set(ARSIP_ENDPOINT, "https://minio.example.test")
            .set(ARSIP_JOB_ACCESS_KEY_ID, "fake-akses-job")
            .set(ARSIP_JOB_SECRET_ACCESS_KEY, "fake-rahasia-s3-job")
            .set(ARSIP_RESTORE_ACCESS_KEY_ID, "fake-akses-restore")
            .set(ARSIP_RESTORE_SECRET_ACCESS_KEY, "fake-rahasia-s3-restore")
            .set(ARSIP_KEK, "fake-kek-arsip")
            .set(ARSIP_IZINKAN_SATU_AKUN, "ya")
    }

    #[test]
    fn jalur_arsip_mati_selama_tidak_ada_variabel_arsip() {
        let cfg = Config::load(Component::Worker, &worker_ok()).expect("worker biasa");
        assert!(cfg.arsip.is_none());
        // empty values (compose passes them to every component) do not switch the lanes on
        let src = worker_ok().set(ARSIP_BUCKET, "").set(ARSIP_KEK, " ");
        assert!(
            Config::load(Component::Worker, &src)
                .unwrap()
                .arsip
                .is_none()
        );
    }

    #[test]
    fn jalur_arsip_aktif_membaca_semuanya() {
        let cfg = Config::load(Component::Worker, &arsip_ok()).expect("arsip");
        let a = cfg.arsip.as_ref().expect("lanes on");
        assert_eq!(a.bucket, "poolrouter-arsip-uji");
        assert_eq!(a.endpoint.as_deref(), Some("https://minio.example.test"));
        assert_eq!(a.region, "us-east-1");
        assert!(!a.allow_http);
        assert_eq!(a.nik_hmac_key.expose_secret(), "fake-secret");
        let dump = format!("{cfg:?}");
        assert_eq!(a.job.access_key_id.expose_secret(), "fake-akses-job");
        assert_eq!(
            a.job.secret_access_key.expose_secret(),
            "fake-rahasia-s3-job"
        );
        assert_eq!(
            a.restore.access_key_id.expose_secret(),
            "fake-akses-restore"
        );
        assert_eq!(
            a.restore.secret_access_key.expose_secret(),
            "fake-rahasia-s3-restore"
        );
        for rahasia in [
            "fake-akses-job",
            "fake-rahasia-s3-job",
            "fake-akses-restore",
            "fake-rahasia-s3-restore",
            "fake-kek-arsip",
            "fake-db",
        ] {
            assert!(!dump.contains(rahasia), "{rahasia} bocor ke Debug");
        }
    }

    #[test]
    fn jalur_arsip_menolak_start_tanpa_izin_satu_akun() {
        // With one database account nothing in the database limits who may delete online rows, so the lanes need
        // an explicit `ya` (dev, ci); a missing, empty or other value is refused, naming the variable.
        for nilai in [None, Some(""), Some("true"), Some("tidak")] {
            let mut src = arsip_ok().unset(ARSIP_IZINKAN_SATU_AKUN);
            if let Some(n) = nilai {
                src = src.set(ARSIP_IZINKAN_SATU_AKUN, n);
            }
            let p = problems(Config::load(Component::Worker, &src));
            assert!(
                matches!(p.as_slice(), [Problem::Ditolak { var, .. }] if var == ARSIP_IZINKAN_SATU_AKUN),
                "{nilai:?}: {p:?}"
            );
        }
        // the override alone does not switch the lanes on
        let src = worker_ok().set(ARSIP_IZINKAN_SATU_AKUN, "ya");
        assert!(
            Config::load(Component::Worker, &src)
                .unwrap()
                .arsip
                .is_none()
        );
    }

    #[test]
    fn satu_variabel_arsip_mewajibkan_sisanya_dan_menyebut_namanya() {
        // only the bucket: the credentials and the KEK are missing
        let src = worker_ok()
            .set(ARSIP_BUCKET, "b")
            .set(ARSIP_IZINKAN_SATU_AKUN, "ya");
        let p = problems(Config::load(Component::Worker, &src));
        for var in [
            ARSIP_JOB_ACCESS_KEY_ID,
            ARSIP_JOB_SECRET_ACCESS_KEY,
            ARSIP_RESTORE_ACCESS_KEY_ID,
            ARSIP_RESTORE_SECRET_ACCESS_KEY,
            ARSIP_KEK,
        ] {
            assert!(p.contains(&Problem::Missing(var.into())), "{var}: {p:?}");
        }
        // a secret alone (no bucket) also switches the lanes on, and the bucket is then missing
        let src = worker_ok().set(ARSIP_KEK, "fake-kek-arsip");
        assert!(
            problems(Config::load(Component::Worker, &src))
                .contains(&Problem::Missing(ARSIP_BUCKET.into()))
        );
    }

    #[test]
    fn rahasia_arsip_value_first_dengan_file_sebagai_cadangan_dan_tidak_keduanya() {
        let src = arsip_ok()
            .unset(ARSIP_KEK)
            .set("POOLROUTER_ARSIP_KEK_FILE", "/run/secrets/arsip_kek")
            .file("/run/secrets/arsip_kek", "fake-kek-dari-berkas\n");
        let cfg = Config::load(Component::Worker, &src).unwrap();
        assert_eq!(
            cfg.arsip.unwrap().kek.expose_secret(),
            "fake-kek-dari-berkas"
        );
        let src = arsip_ok().set("POOLROUTER_ARSIP_KEK_FILE", "/run/secrets/arsip_kek");
        let err = Config::load(Component::Worker, &src).unwrap_err();
        assert!(
            matches!(err.problems.as_slice(), [Problem::Ditolak { var, .. }] if var == ARSIP_KEK)
        );
        assert!(!err.to_string().contains("fake-"));
    }

    #[test]
    fn nilai_placeholder_untuk_rahasia_arsip_ditolak() {
        for var in [ARSIP_JOB_SECRET_ACCESS_KEY, ARSIP_RESTORE_SECRET_ACCESS_KEY] {
            let src = arsip_ok().set(var, "GANTI-LEWAT-DEV-ENV-GEN");
            let p = problems(Config::load(Component::Worker, &src));
            assert!(
                matches!(p.as_slice(), [Problem::Ditolak { var: v, .. }] if v == var),
                "{var}: {p:?}"
            );
        }
    }

    #[test]
    fn dua_pasang_kredensial_bucket_masing_masing_value_first_dengan_file_cadangan() {
        // each pair member takes its own `_FILE` fallback
        let src = arsip_ok()
            .unset(ARSIP_RESTORE_SECRET_ACCESS_KEY)
            .set(
                "POOLROUTER_ARSIP_RESTORE_SECRET_ACCESS_KEY_FILE",
                "/run/secrets/restore_s3",
            )
            .file("/run/secrets/restore_s3", "rahasia-restore-dari-berkas\n");
        let a = Config::load(Component::Worker, &src)
            .unwrap()
            .arsip
            .unwrap();
        assert_eq!(
            a.restore.secret_access_key.expose_secret(),
            "rahasia-restore-dari-berkas"
        );
        assert_eq!(
            a.job.secret_access_key.expose_secret(),
            "fake-rahasia-s3-job"
        );
        // value and file at once is refused, for a member of either pair
        for var in [ARSIP_JOB_ACCESS_KEY_ID, ARSIP_RESTORE_ACCESS_KEY_ID] {
            let src = arsip_ok().set(&format!("{var}_FILE"), "/run/secrets/x");
            let p = problems(Config::load(Component::Worker, &src));
            assert!(
                matches!(p.as_slice(), [Problem::Ditolak { var: v, .. }] if v == var),
                "{var}: {p:?}"
            );
        }
    }

    #[test]
    fn kredensial_restore_wajib_ada_dan_berbeda_dari_kredensial_job() {
        // the restore pair missing: both of its variables are named, the archive pair is fine
        let src = arsip_ok()
            .unset(ARSIP_RESTORE_ACCESS_KEY_ID)
            .unset(ARSIP_RESTORE_SECRET_ACCESS_KEY);
        let p = problems(Config::load(Component::Worker, &src));
        assert_eq!(
            p,
            vec![
                Problem::Missing(ARSIP_RESTORE_ACCESS_KEY_ID.into()),
                Problem::Missing(ARSIP_RESTORE_SECRET_ACCESS_KEY.into()),
            ]
        );
        // the same access key id for both lanes defeats the split: refused, naming the restore variable only
        let src = arsip_ok().set(ARSIP_RESTORE_ACCESS_KEY_ID, "fake-akses-job");
        let p = problems(Config::load(Component::Worker, &src));
        assert!(
            matches!(p.as_slice(), [Problem::Ditolak { var, .. }] if var == ARSIP_RESTORE_ACCESS_KEY_ID),
            "{p:?}"
        );
    }

    #[test]
    fn http_ke_bucket_hanya_untuk_dev_dan_ci() {
        let http = || arsip_ok().set(ARSIP_ENDPOINT, "http://minio:9000");
        // http without the switch is refused even in dev
        let p = problems(Config::load(Component::Worker, &http()));
        assert!(matches!(p.as_slice(), [Problem::Ditolak { var, .. }] if var == ARSIP_ENDPOINT));
        // the switch in dev works
        let cfg = Config::load(Component::Worker, &http().set(ARSIP_ALLOW_HTTP, "true")).unwrap();
        assert!(cfg.arsip.unwrap().allow_http);
        // the switch in prod is refused, whatever the endpoint
        for ke in ["prod", "staging", "poc"] {
            let src = http().set(ENV, ke).set(ARSIP_ALLOW_HTTP, "true");
            let p = problems(Config::load(Component::Worker, &src));
            assert!(
                p.iter()
                    .any(|x| matches!(x, Problem::Ditolak { var, .. } if var == ARSIP_ALLOW_HTTP)),
                "{ke}: {p:?}"
            );
        }
        // junk is invalid
        let src = arsip_ok().set(ARSIP_ALLOW_HTTP, "ya");
        assert!(
            problems(Config::load(Component::Worker, &src))
                .contains(&Problem::Invalid(ARSIP_ALLOW_HTTP.into()))
        );
    }

    #[test]
    fn kunci_nik_ditolak_di_controller_migrate_dan_cli_dalam_dua_bentuk() {
        let cli = || {
            Fake::default()
                .set(ENV, "ci")
                .set("POOLROUTER_DB_HOST", "postgres")
                .set("POOLROUTER_DB_PORT", "5432")
                .set("POOLROUTER_DB_NAME", "poolrouter")
                .set("POOLROUTER_DB_SSLMODE", "disable")
                .set(DB_USER, "poolrouter")
                .set(DB_PASSWORD, "fake-db")
        };
        let kasus: [(&str, Component, Fake); 3] = [
            ("controller", Component::Controller, controller_ok()),
            ("migrate", Component::Migrate, migrate_base()),
            ("cli", Component::Cli, cli()),
        ];
        for (nama, component, dasar) in kasus {
            // clean config loads without the key
            assert!(Config::load(component, &dasar).is_ok(), "{nama}: dasar");
            for var in [NIK_HMAC.to_owned(), format!("{NIK_HMAC}_FILE")] {
                let src = match component {
                    Component::Controller => controller_ok().set(&var, "/run/secrets/x"),
                    Component::Migrate => migrate_base().set(&var, "/run/secrets/x"),
                    _ => cli().set(&var, "/run/secrets/x"),
                };
                let err = Config::load(component, &src).unwrap_err();
                assert_eq!(
                    err.problems,
                    vec![Problem::NotAllowed(var.clone())],
                    "{nama} {var}"
                );
            }
        }
        // the two that hash NIKs keep it
        assert!(Config::load(Component::Webserver, &webserver_ok()).is_ok());
        assert!(Config::load(Component::Worker, &arsip_ok()).is_ok());
    }

    #[test]
    fn rahasia_arsip_ditolak_di_luar_worker_dalam_dua_bentuk() {
        for var in [
            ARSIP_KEK,
            ARSIP_JOB_ACCESS_KEY_ID,
            ARSIP_JOB_SECRET_ACCESS_KEY,
            ARSIP_RESTORE_ACCESS_KEY_ID,
            ARSIP_RESTORE_SECRET_ACCESS_KEY,
        ] {
            for nama in [var.to_owned(), format!("{var}_FILE")] {
                let src = controller_ok().set(&nama, "/run/secrets/x");
                let err = Config::load(Component::Controller, &src).unwrap_err();
                assert_eq!(
                    err.problems,
                    vec![Problem::NotAllowed(nama.clone())],
                    "{nama}"
                );
            }
        }
        // the bucket name is not a secret: the controller ignores it
        assert!(
            Config::load(
                Component::Controller,
                &controller_ok().set(ARSIP_BUCKET, "b")
            )
            .is_ok()
        );
    }
}
