//! Session endpoints: `getSesi`, `perpanjangSesi`, `logout` (ADR-0003 rev 5
//! §3.6, §3.6f). The time rules and the SQL live in `core::admin`; this module
//! only maps HTTP onto them: cookie in, JSON or problem out.
//!
//! Rules that are visible at this layer:
//! - `getSesi` is a GET and never writes (the store's `status` is a SELECT).
//! - `perpanjangSesi` and `logout` are POST, so the `Origin` check runs first:
//!   a foreign origin gets 403 and the session row is not read, let alone
//!   changed (AC "terakhir_aktif tidak berubah").
//! - The extension answers 200 with the three-field body, no `Set-Cookie`, no
//!   token rotation. `logout` is the only endpoint here that sets a cookie, and
//!   it only expires it.
//! - Every failure to identify a session is the same 401, whatever the reason
//!   (unknown, idle, absolute): the client cannot tell them apart.
//! - `Cache-Control: no-store` comes from the router layer on every response.

use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use chrono::{DateTime, Utc};
use poolrouter_core::admin::mfa::MfaStore;
use poolrouter_core::admin::origin;
use poolrouter_core::admin::pra_sesi::PraSesiStore;
use poolrouter_core::admin::sesi_store::{SesiDitolak, SesiStore};
use poolrouter_core::admin::token::HashToken;
use poolrouter_core::admin::{AsalUi, TokenSesi};
use poolrouter_core::config::{Environment, LoginPassword};
use poolrouter_core::nik_hmac::KunciNikHmac;
use poolrouter_core::secret::Brankas;
use sqlx::PgPool;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::downstream::kuota_gerbang::KuotaRedisMalas;

use super::batas_ip::BatasIp;
use super::pembatas::PembatasLogin;
use super::{
    allowlist, ambang, arsip, dasbor, endpoint, k20, k20_entitas, klien, kredensial, log, login,
    me, mfa, mfa_mandiri, oidc, pengguna, pool, provider, secret, upstream_secret, webhook,
};

use crate::api::problem::{ProblemKodeAdmin, ValidasiErrorAdmin, detail_validasi};
use crate::api::problem_admin::ProblemAdmin;

/// Cookie name (`__Host-` prefix: Secure, Path=/, no Domain).
pub const COOKIE_SESI: &str = "__Host-pr_session";

/// The clock is injected so tests can move time instead of sleeping.
pub type Jam = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

#[derive(Clone)]
pub struct AdminState {
    pub sesi: SesiStore,
    /// The `pr_admin_api` pool. It is the only pool admin handlers can reach;
    /// the downstream router never receives it (ADR-0001 §7.2).
    pub pool: PgPool,
    pub k20: k20::K20Service,
    pub asal: AsalUi,
    pub jam: Jam,
    pub pembatas: Arc<PembatasLogin>,
    /// The KEK-backed envelope for `provider_secret` (AC-8, AC-11).
    pub brankas: Arc<Brankas>,
    /// TOTP enrollment and verification (ADR-0006 §9).
    pub mfa: MfaStore,
    /// The one-time token between the password step and the code step (MF2).
    pub pra_sesi: PraSesiStore,
    /// Who may log in with a password (`POOLROUTER_ADMIN_LOGIN_PASSWORD`).
    pub login_password: LoginPassword,
    /// Prometheus for `getDashboard`; `None` (the default) makes it answer 503.
    pub prometheus: Option<Arc<dasbor::PrometheusKlien>>,
    /// The identity provider client, present exactly when `POOLROUTER_OIDC_ISSUER` is set. `None`
    /// (the default) means SSO is off: `GET /auth/metode` says so and the SSO operations answer 404
    /// or 409.
    pub oidc: Option<Arc<oidc::Layanan>>,
    /// Per-address limiter of the two public SSO navigations.
    pub batas_ip: Arc<BatasIp>,
    /// The deployment environment (`POOLROUTER_ENV`). Only `grantUserRole` reads it: an auditor role
    /// in `poc` needs `berlaku_sampai`. The default is `prod`, which adds no extra rule, so a test
    /// state or a caller that forgets `dengan_env` never refuses a grant the production would accept.
    pub env: Environment,
    /// The keyed HMAC of a NIK (`POOLROUTER_NIK_HMAC_KEY`): the audit rows of NIK searches and exports, and the
    /// pseudonyms of restore requests, are made with it. `None` (the default of a test state) makes every operation
    /// that needs a pseudonym answer 503 instead of falling back to an unkeyed digest.
    pub kunci_nik: Option<Arc<KunciNikHmac>>,
    /// Redis for the health of upstream pools (ADR-0014): read by `getUpstreamPoolKesehatan`, cleared when a
    /// secret override changes. Lazy, like the downstream gate: Redis being down at start is not a startup failure.
    pub kuota: Arc<KuotaRedisMalas>,
}

impl AdminState {
    pub fn baru(
        pool: PgPool,
        asal: AsalUi,
        pembatas: PembatasLogin,
        brankas: Brankas,
        redis: redis::Client,
    ) -> Self {
        let k20 = k20::K20Service::baru(pool.clone());
        let batas_ip = Arc::new(BatasIp::baru(redis.clone()));
        let kuota = KuotaRedisMalas::baru(redis.clone());
        Self {
            sesi: SesiStore::baru(pool.clone()),
            mfa: MfaStore::baru(pool.clone(), brankas.clone()),
            pool,
            k20,
            asal,
            jam: Arc::new(Utc::now),
            pembatas: Arc::new(pembatas),
            brankas: Arc::new(brankas),
            pra_sesi: PraSesiStore::baru(redis),
            login_password: LoginPassword::default(),
            prometheus: None,
            oidc: None,
            batas_ip,
            env: Environment::Prod,
            kunci_nik: None,
            kuota,
        }
    }

    /// Sets the deployment environment (`POOLROUTER_ENV`).
    pub fn dengan_env(mut self, env: Environment) -> Self {
        self.env = env;
        self
    }

    /// Installs the NIK HMAC key (`POOLROUTER_NIK_HMAC_KEY`).
    pub fn dengan_kunci_nik(mut self, kunci: KunciNikHmac) -> Self {
        self.kunci_nik = Some(Arc::new(kunci));
        self
    }

    /// Turns SSO on with an identity provider client (`POOLROUTER_OIDC_*`).
    pub fn dengan_oidc(mut self, layanan: oidc::Layanan) -> Self {
        self.oidc = Some(Arc::new(layanan));
        self
    }

    /// Sets the Prometheus client for `getDashboard` (`POOLROUTER_PROMETHEUS_URL`).
    pub fn dengan_prometheus(mut self, klien: Option<dasbor::PrometheusKlien>) -> Self {
        self.prometheus = klien.map(Arc::new);
        self
    }

    /// Restricts password login (`POOLROUTER_ADMIN_LOGIN_PASSWORD`). The default is everyone.
    pub fn dengan_login_password(mut self, mode: LoginPassword) -> Self {
        self.login_password = mode;
        self
    }

    pub fn dengan_jam(mut self, jam: Jam) -> Self {
        self.jam = jam;
        self
    }
}

pub fn router(state: AdminState) -> Router {
    Router::new()
        .route("/admin/v1/auth/sesi", get(get_sesi))
        .route("/admin/v1/auth/sesi/perpanjang", post(perpanjang_sesi))
        .route("/admin/v1/auth/logout", post(logout))
        .route("/admin/v1/auth/login", post(login::login))
        .route("/admin/v1/auth/mfa", post(mfa::mfa))
        .route("/admin/v1/auth/metode", get(login::get_metode_auth))
        .route("/admin/v1/auth/oidc/mulai", get(oidc::mulai))
        .route("/admin/v1/auth/oidc/callback", get(oidc::callback))
        .route("/admin/v1/auth/me/sso/tautkan", post(oidc::tautkan_mandiri))
        .route("/admin/v1/auth/me/sso/lepas", post(oidc::lepas_mandiri))
        .route("/admin/v1/auth/me", get(me::get_me))
        .route(
            "/admin/v1/auth/me/mfa/daftar",
            post(mfa_mandiri::mulai_daftar),
        )
        .route(
            "/admin/v1/auth/me/mfa/daftar/konfirmasi",
            post(mfa_mandiri::konfirmasi_daftar),
        )
        .route(
            "/admin/v1/auth/me/mfa/nonaktifkan",
            post(mfa_mandiri::nonaktifkan),
        )
        .route(
            "/admin/v1/auth/me/mfa/kode-pemulihan",
            post(mfa_mandiri::ganti_kode_pemulihan),
        )
        .route(
            "/admin/v1/auth/me/mfa/verifikasi",
            post(mfa_mandiri::verifikasi_sesi),
        )
        .route(
            "/admin/v1/auth/me/preferensi",
            axum::routing::patch(me::update_preferensi),
        )
        .route("/admin/v1/auth/me/password", post(pengguna::ganti_password))
        // User management (platform admin only, every write behind a fresh MFA step-up).
        .route(
            "/admin/v1/users",
            get(pengguna::list_users).post(pengguna::create_user),
        )
        .route("/admin/v1/users/{id}", get(pengguna::get_user))
        .route(
            "/admin/v1/users/{id}/password/reset",
            post(pengguna::reset_user_password),
        )
        .route(
            "/admin/v1/users/{id}/peran",
            post(pengguna::grant_user_role),
        )
        .route(
            "/admin/v1/users/{id}/peran/{peran}/cabut",
            post(pengguna::revoke_user_role),
        )
        .route(
            "/admin/v1/users/{id}/nonaktifkan",
            post(pengguna::nonaktifkan_user),
        )
        .route(
            "/admin/v1/users/{id}/aktifkan",
            post(pengguna::aktifkan_user),
        )
        .route(
            "/admin/v1/users/{id}/mfa/reset",
            post(pengguna::reset_user_mfa),
        )
        .route(
            "/admin/v1/users/{id}/sso/lepas",
            post(pengguna::unlink_user_sso),
        )
        .route("/admin/v1/secrets", get(secret::list_secrets))
        // T7: request log, auditor search, payload opening, export, audit read.
        .route("/admin/v1/log/cari", post(log::search_log))
        .route("/admin/v1/log/ekspor", post(log::export_log))
        .route("/admin/v1/log/{kode_transaksi}", get(log::get_log_entry))
        .route(
            "/admin/v1/auditor/log/cari-nik",
            post(log::search_log_by_nik),
        )
        .route(
            "/admin/v1/auditor/arsip/restore",
            get(arsip::list_arsip_restore).post(arsip::create_arsip_restore),
        )
        .route(
            "/admin/v1/auditor/providers",
            get(arsip::list_providers_auditor),
        )
        .route("/admin/v1/auditor/payload", post(log::open_payload))
        .route(
            "/admin/v1/auditor/log/ekspor",
            post(log::export_log_auditor),
        )
        .route(
            "/admin/v1/auditor/audit-akses/cari",
            post(log::search_audit_akses),
        )
        .route(
            "/admin/v1/secrets/{nama}",
            put(secret::put_secret).delete(secret::delete_secret),
        )
        // An empty name arrives as a path with no segment. It is a validation
        // failure (AC-7), not an unrouted path, so it reaches the same handlers.
        .route(
            "/admin/v1/secrets/",
            put(secret::put_secret_kosong).delete(secret::delete_secret_kosong),
        )
        .route(
            "/admin/v1/clients",
            get(klien::list_clients).post(klien::create_client),
        )
        .route(
            "/admin/v1/providers",
            get(provider::list_providers).post(provider::create_provider),
        )
        .route(
            "/admin/v1/providers/{id}",
            get(provider::get_provider).put(provider::update_provider),
        )
        .route(
            "/admin/v1/clients/{id}",
            get(klien::get_client).put(klien::update_client),
        )
        .route(
            "/admin/v1/clients/{id}/credentials",
            get(kredensial::list_credentials).post(kredensial::create_credential),
        )
        .route(
            "/admin/v1/clients/{id}/pratinjau-nonaktif",
            get(klien::pratinjau_nonaktifkan_client),
        )
        .route(
            "/admin/v1/clients/{id}/nonaktifkan",
            post(klien::nonaktifkan_client),
        )
        .route(
            "/admin/v1/clients/{id}/aktifkan",
            post(klien::aktifkan_client),
        )
        .route(
            "/admin/v1/credentials/{id}/pratinjau-cabut",
            get(kredensial::pratinjau_cabut_credential),
        )
        .route(
            "/admin/v1/credentials/{id}/cabut",
            post(kredensial::cabut_credential),
        )
        .route(
            "/admin/v1/credentials/{id}/aktifkan",
            post(kredensial::aktifkan_credential),
        )
        .route(
            "/admin/v1/clients/{id}/webhook",
            get(webhook::get_webhook_config).put(webhook::put_webhook_config),
        )
        .route(
            "/admin/v1/clients/{id}/webhook/rotasi-secret",
            post(webhook::rotate_webhook_secret),
        )
        .route(
            "/admin/v1/clients/{id}/webhook/log",
            get(webhook::list_webhook_log),
        )
        .route(
            "/admin/v1/webhook-allowlist",
            get(allowlist::list_allowlist),
        )
        // ARC-53: upstream/downstream pool dan quota tracker.
        .route(
            "/admin/v1/upstream-pools",
            get(pool::list_upstream_pools).post(pool::create_upstream_pool),
        )
        .route(
            "/admin/v1/upstream-pools/{id}",
            get(pool::get_upstream_pool).put(pool::update_upstream_pool),
        )
        // ADR-0014 D2/D3: secret per akun dan kesehatan akun.
        .route(
            "/admin/v1/upstream-pools/{id}/secrets",
            get(upstream_secret::list_upstream_pool_secrets),
        )
        .route(
            "/admin/v1/upstream-pools/{id}/secrets/{nama}",
            put(upstream_secret::put_upstream_pool_secret)
                .delete(upstream_secret::delete_upstream_pool_secret),
        )
        .route(
            "/admin/v1/upstream-pools/{id}/kesehatan",
            get(upstream_secret::get_upstream_pool_kesehatan),
        )
        .route(
            "/admin/v1/downstream-pools",
            get(pool::list_downstream_pools).post(pool::create_downstream_pool),
        )
        .route(
            "/admin/v1/downstream-pools/{id}",
            get(pool::get_downstream_pool).put(pool::update_downstream_pool),
        )
        .route("/admin/v1/kuota", get(pool::get_quota_tracker))
        // BE-3: dashboard dari Prometheus dan ambang alert.
        .route("/admin/v1/dashboard", get(dasbor::get_dashboard))
        .route("/admin/v1/alert/ambang", get(ambang::list_alert_thresholds))
        .route(
            "/admin/v1/alert/ambang/{nama}",
            put(ambang::update_alert_threshold),
        )
        // ARC-54: endpoint berversi dan penugasan client ke endpoint.
        .route(
            "/admin/v1/endpoints",
            get(endpoint::list_endpoints).post(endpoint::create_endpoint),
        )
        .route(
            "/admin/v1/endpoints/{id}",
            get(endpoint::get_endpoint).put(endpoint::update_endpoint),
        )
        .route(
            "/admin/v1/clients/{id}/endpoints",
            get(endpoint::get_client_endpoints).put(endpoint::set_client_endpoints),
        )
        .route(
            "/admin/v1/webhook-allowlist/{domain}",
            put(allowlist::put_allowlist_entry).delete(allowlist::delete_allowlist_entry),
        )
        // ARC-168: K-20 endpoint, downstream pool, upstream pool, provider.
        .route(
            "/admin/v1/endpoints/{id}/pratinjau-nonaktif",
            get(k20_entitas::pratinjau_nonaktifkan_endpoint),
        )
        .route(
            "/admin/v1/endpoints/{id}/nonaktifkan",
            post(k20_entitas::nonaktifkan_endpoint),
        )
        .route(
            "/admin/v1/endpoints/{id}/aktifkan",
            post(k20_entitas::aktifkan_endpoint),
        )
        .route(
            "/admin/v1/downstream-pools/{id}/pratinjau-nonaktif",
            get(k20_entitas::pratinjau_nonaktifkan_downstream_pool),
        )
        .route(
            "/admin/v1/downstream-pools/{id}/nonaktifkan",
            post(k20_entitas::nonaktifkan_downstream_pool),
        )
        .route(
            "/admin/v1/downstream-pools/{id}/aktifkan",
            post(k20_entitas::aktifkan_downstream_pool),
        )
        .route(
            "/admin/v1/upstream-pools/{id}/pratinjau-nonaktif",
            get(k20_entitas::pratinjau_nonaktifkan_upstream_pool),
        )
        .route(
            "/admin/v1/upstream-pools/{id}/nonaktifkan",
            post(k20_entitas::nonaktifkan_upstream_pool),
        )
        .route(
            "/admin/v1/upstream-pools/{id}/aktifkan",
            post(k20_entitas::aktifkan_upstream_pool),
        )
        .route(
            "/admin/v1/providers/{id}/pratinjau-nonaktif",
            get(k20_entitas::pratinjau_nonaktifkan_provider),
        )
        .route(
            "/admin/v1/providers/{id}/nonaktifkan",
            post(k20_entitas::nonaktifkan_provider),
        )
        .route(
            "/admin/v1/providers/{id}/aktifkan",
            post(k20_entitas::aktifkan_provider),
        )
        .with_state(state)
        .layer(RequestBodyLimitLayer::new(16 * 1024))
        .layer(axum::middleware::from_fn(
            crate::api::penolakan::ke_problem_admin,
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
}

/// A problem response; `detail` is never set (R-16). Boxed: `ProblemAdmin` is
/// large and `Galat` travels in every `Result` (clippy::result_large_err).
pub(super) struct Galat(Box<ProblemAdmin>, Option<u64>);

impl Galat {
    pub(super) fn baru(status: StatusCode, kode: ProblemKodeAdmin) -> Self {
        Self(Box::new(ProblemAdmin::new(kode, status.as_u16())), None)
    }

    pub(super) fn tidak_terautentikasi() -> Self {
        Self::baru(
            StatusCode::UNAUTHORIZED,
            ProblemKodeAdmin::TidakTerautentikasi,
        )
    }

    /// 422 `validasi_gagal` per failing field (AC-7).
    pub(super) fn validasi(errors: Vec<ValidasiErrorAdmin>) -> Self {
        let mut problem = ProblemAdmin::new(ProblemKodeAdmin::ValidasiGagal, 422);
        problem.detail = detail_validasi(errors.len());
        problem.errors = Some(errors);
        Self(Box::new(problem), None)
    }

    /// Isi problem, untuk unit test modul admin.
    #[cfg(test)]
    pub(super) fn problem(&self) -> &ProblemAdmin {
        &self.0
    }

    /// 422 dengan kode problem selain `validasi_gagal` (mis.
    /// `metadata_wajib_hilang`, M-R1), tetap membawa semua `errors` (AC-7).
    pub(super) fn validasi_dengan_kode(
        kode: ProblemKodeAdmin,
        errors: Vec<ValidasiErrorAdmin>,
    ) -> Self {
        let mut problem = ProblemAdmin::new(kode, 422);
        problem.detail = detail_validasi(errors.len());
        problem.errors = Some(errors);
        Self(Box::new(problem), None)
    }

    /// 409 whose `detail` describes the conflict in an English sentence without
    /// echoing a value (the provider names that still use a secret, the
    /// credential that is still in use).
    pub(super) fn konflik(kode: ProblemKodeAdmin, detail: impl Into<String>) -> Self {
        let mut problem = ProblemAdmin::new(kode, 409);
        problem.detail = detail.into();
        Self(Box::new(problem), None)
    }

    /// 409 for a state conflict: the English `tipe` (for example
    /// `already_linked`) is the one `errors[]` item with an empty `loc`, so the
    /// console can tell the sub-cases apart without parsing `detail`.
    pub(super) fn konflik_tipe(
        kode: ProblemKodeAdmin,
        tipe: &'static str,
        detail: &'static str,
    ) -> Self {
        let mut problem = ProblemAdmin::new(kode, 409);
        problem.detail = detail.to_owned();
        problem.errors = Some(vec![ValidasiErrorAdmin {
            loc: Vec::new(),
            tipe: tipe.to_owned(),
            msg: detail.to_owned(),
            ctx: None,
        }]);
        Self(Box::new(problem), None)
    }

    /// The one mapping from an axum `JsonRejection` to a problem (RFC 9110): malformed syntax is
    /// 400, a body that is not `application/json` is 415, and well-formed JSON that does not fit
    /// the schema is 422 with `errors[]` naming the field (never its value). Handlers that take
    /// `Result<Json<_>, JsonRejection>` call this instead of choosing a status themselves.
    pub(super) fn dari_json(e: &axum::extract::rejection::JsonRejection) -> Self {
        use axum::extract::rejection::JsonRejection as J;
        match e {
            J::JsonSyntaxError(_) | J::BytesRejection(_) => {
                Self::baru(StatusCode::BAD_REQUEST, ProblemKodeAdmin::ValidasiGagal)
            }
            J::MissingJsonContentType(_) => Self::baru(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                ProblemKodeAdmin::ValidasiGagal,
            ),
            _ => {
                let kolom = crate::api::penolakan::kolom_dari_teks(&e.body_text());
                Self::validasi(
                    kolom
                        .into_iter()
                        .map(|(field, kode)| ValidasiErrorAdmin::dari_kode(&field, kode, None))
                        .collect(),
                )
            }
        }
    }

    /// 422 for a JSON value that parsed but does not fit the schema, given only the serde message.
    /// Same field extraction as [`Self::dari_json`]: only `missing field` and `unknown field` names that
    /// match the safe pattern are reported, never a value.
    pub(super) fn dari_json_data(pesan: &str) -> Self {
        let kolom = crate::api::penolakan::kolom_dari_teks(pesan);
        Self::validasi(
            kolom
                .into_iter()
                .map(|(field, kode)| ValidasiErrorAdmin::dari_kode(&field, kode, None))
                .collect(),
        )
    }

    pub(super) fn tidak_ditemukan() -> Self {
        Self::baru(StatusCode::NOT_FOUND, ProblemKodeAdmin::TidakDitemukan)
    }

    fn origin() -> Self {
        Self::baru(StatusCode::FORBIDDEN, ProblemKodeAdmin::OriginTidakValid)
    }

    /// 429 with `Retry-After` (whole seconds, at least 1).
    pub(super) fn dibatasi(detik: u64) -> Self {
        let mut g = Self::baru(
            StatusCode::TOO_MANY_REQUESTS,
            ProblemKodeAdmin::LoginDibatasi,
        );
        g.1 = Some(detik.max(1));
        g
    }

    pub(super) fn layanan() -> Self {
        Self::baru(
            StatusCode::SERVICE_UNAVAILABLE,
            ProblemKodeAdmin::LayananTidakTersedia,
        )
    }

    /// 503 with `Retry-After` (whole seconds): a dependency is down and the client
    /// can try again later (the dashboard without Prometheus).
    pub(super) fn layanan_coba_lagi(detik: u64) -> Self {
        let mut g = Self::layanan();
        g.1 = Some(detik.max(1));
        g
    }
}

impl IntoResponse for Galat {
    fn into_response(self) -> Response {
        let status =
            StatusCode::from_u16(self.0.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let body = serde_json::to_vec(&self.0).unwrap_or_default();
        let mut res = (status, body).into_response();
        res.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/problem+json"),
        );
        if let Some(detik) = self.1 {
            res.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(detik));
        }
        res
    }
}

/// The session token from the `Cookie` header, if present and well formed.
/// A malformed token is treated as absent: 401 either way.
fn token_dari_cookie(headers: &HeaderMap) -> Option<TokenSesi> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pasang| pasang.trim().split_once('='))
        .find(|(nama, _)| *nama == COOKIE_SESI)
        .and_then(|(_, nilai)| TokenSesi::dari_b64(nilai).ok())
}

pub(super) fn hash_dari_cookie(headers: &HeaderMap) -> Result<HashToken, Galat> {
    token_dari_cookie(headers)
        .map(|t| t.hash())
        .ok_or_else(Galat::tidak_terautentikasi)
}

pub(super) fn periksa_origin(
    method: &Method,
    headers: &HeaderMap,
    asal: &AsalUi,
) -> Result<(), Galat> {
    origin::periksa(method.as_str(), headers, asal).map_err(|alasan| {
        tracing::warn!(alasan = %alasan, "admin: origin ditolak");
        Galat::origin()
    })
}

fn galat_store(e: &poolrouter_core::admin::GalatSesi) -> Galat {
    // The driver text can carry connection details; log the kind only.
    tracing::error!(error = %e, "admin: penyimpanan sesi gagal");
    Galat::layanan()
}

fn ditolak(alasan: SesiDitolak) -> Galat {
    tracing::debug!(?alasan, "admin: sesi ditolak");
    Galat::tidak_terautentikasi()
}

async fn get_sesi(State(s): State<AdminState>, headers: HeaderMap) -> Result<Response, Galat> {
    let hash = hash_dari_cookie(&headers)?;
    let status = s
        .sesi
        .status(&hash, (s.jam)())
        .await
        .map_err(|e| galat_store(&e))?
        .map_err(ditolak)?;
    Ok((StatusCode::OK, axum::Json(status)).into_response())
}

async fn perpanjang_sesi(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, Galat> {
    periksa_origin(&method, &headers, &s.asal)?;
    let hash = hash_dari_cookie(&headers)?;
    let status = s
        .sesi
        .perpanjang(&hash, (s.jam)())
        .await
        .map_err(|e| galat_store(&e))?
        .map_err(ditolak)?;
    Ok((StatusCode::OK, axum::Json(status)).into_response())
}

async fn logout(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, Galat> {
    periksa_origin(&method, &headers, &s.asal)?;
    let hash = hash_dari_cookie(&headers)?;
    let ada = s.sesi.cabut(&hash).await.map_err(|e| galat_store(&e))?;
    if !ada {
        return Err(Galat::tidak_terautentikasi());
    }
    let mut res = StatusCode::NO_CONTENT.into_response();
    res.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_static(
            "__Host-pr_session=; Max-Age=0; Path=/; HttpOnly; Secure; SameSite=Strict",
        ),
    );
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dengan_cookie(v: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, HeaderValue::from_str(v).unwrap());
        h
    }

    #[test]
    fn token_dipilih_dari_antara_cookie_lain() {
        let t = TokenSesi::baru();
        let h = dengan_cookie(&format!("a=1; {}={}; b=2", COOKIE_SESI, t.sebagai_b64()));
        assert!(token_dari_cookie(&h).unwrap() == t);
    }

    #[test]
    fn cookie_salah_bentuk_dianggap_tidak_ada() {
        assert!(token_dari_cookie(&dengan_cookie(&format!("{COOKIE_SESI}=pendek"))).is_none());
        assert!(token_dari_cookie(&dengan_cookie("pr_session=x")).is_none());
        assert!(token_dari_cookie(&HeaderMap::new()).is_none());
    }

    #[test]
    fn nama_cookie_harus_persis() {
        let t = TokenSesi::baru();
        let h = dengan_cookie(&format!("x{}={}", COOKIE_SESI, t.sebagai_b64()));
        assert!(token_dari_cookie(&h).is_none());
    }
}
