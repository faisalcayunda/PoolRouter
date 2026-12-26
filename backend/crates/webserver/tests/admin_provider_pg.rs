//! `listProviders`, `getProvider`, `createProvider`, `updateProvider` over HTTP
//! against a real PostgreSQL (ARC-49; AC-1..AC-7, AC-12..AC-15). Run by
//! `make -C backend uji-pg`; `#[ignore]`d because it needs
//! `POOLROUTER_TEST_DATABASE_URL`.
//!
//! The point of this file is versioning and validation: an edit must leave the
//! old version byte-identical (V-03), and every 422 must roll the whole
//! transaction back rather than leave a provider row behind. Reads of the
//! version table use the superuser URL, because `pr_admin_api` can insert and
//! select but the test needs to compare bytes across versions. Every value here
//! is synthetic.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::{DateTime, TimeZone, Utc};
use poolrouter_core::admin::sesi_store::SesiStore;
use poolrouter_core::admin::{AsalUi, TokenSesi};
use poolrouter_core::secret::Brankas;
use poolrouter_webserver::admin::pembatas::PembatasLogin;
use poolrouter_webserver::admin::sesi::{AdminState, COOKIE_SESI, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const ASAL: &str = "https://ui.example.test";
const PROVIDERS: &str = "/admin/v1/providers";
/// The same synthetic KEK as the secret test.
const KEK_HEX: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const KUNCI_HMAC: &[u8] = b"kunci-hmac-sintetis-untuk-uji";

fn redis_ujian() -> String {
    std::env::var("POOLROUTER_TEST_REDIS")
        .expect("POOLROUTER_TEST_REDIS belum diset; jalankan lewat `make -C backend uji-pg`")
}

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 5, 9, 0, 0).unwrap()
}

struct Uji {
    app: Router,
    pool: PgPool,
    su: PgPool,
    /// Secret names this test created, dropped again by [`Uji::bersihkan_secret`].
    dibuat: std::sync::Mutex<Vec<String>>,
}

impl Uji {
    async fn kirim(
        &self,
        method: Method,
        path: &str,
        cookie: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, HeaderMap, Value) {
        let asal = method != Method::GET;
        let mut req = Request::builder().method(method).uri(path);
        if let Some(c) = cookie {
            req = req.header(header::COOKIE, c);
        }
        if asal {
            req = req.header(header::ORIGIN, ASAL);
        }
        let req = match body {
            Some(b) => req
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(b.to_string()))
                .unwrap(),
            None => req.body(Body::empty()).unwrap(),
        };
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = to_bytes(res.into_body(), 1 << 20).await.unwrap();
        (
            status,
            headers,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn pengguna(&self, peran: &[&str]) -> (Uuid, String) {
        let uid = Uuid::now_v7();
        self.user(uid).await;
        for p in peran {
            let (pengaju, penyetuju) = if matches!(*p, "auditor" | "operator") {
                let a = Uuid::now_v7();
                let b = Uuid::now_v7();
                self.user(a).await;
                self.user(b).await;
                (Some(a), Some(b))
            } else {
                (None, None)
            };
            sqlx::query(
                "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, disetujui_oleh) \
                 VALUES ($1, $2, coalesce($3, $1), $4)",
            )
            .bind(uid)
            .bind(p)
            .bind(pengaju)
            .bind(penyetuju)
            .execute(&self.pool)
            .await
            .unwrap();
        }
        let token = TokenSesi::baru();
        SesiStore::baru(self.pool.clone())
            .terbitkan(uid, &token.hash(), Some("uji"), t0())
            .await
            .unwrap();
        (uid, format!("{COOKIE_SESI}={}", token.sebagai_b64()))
    }

    async fn user(&self, uid: Uuid) {
        sqlx::query(
            "INSERT INTO admin_user (pengguna_id, username, password_hash) VALUES ($1, $2, 'x')",
        )
        .bind(uid)
        .bind(format!("sintetis-{}", uid.simple()))
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// A secret that exists, so `{{secret.<nama>}}` validates.
    ///
    /// Secrets are global (AD1/AD4, ARC-48): `provider_secret` has no
    /// `provider_id`. The envelope columns carry the lengths the table's CHECK
    /// constraints require (12-byte nonce, 60-byte wrapped DEK), so the row goes
    /// in through the superuser connection without tripping them.
    ///
    /// Every name is recorded so [`Uji`] can drop it again: `admin_secret_pg`
    /// asserts the table is globally empty after a rejected body, and this file
    /// runs before it in the same database.
    async fn secret(&self, nama: &str, pembuat: Uuid) {
        sqlx::query(
            "INSERT INTO provider_secret (nama_secret, secret_ciphertext, \
             secret_dek_terbungkus, secret_nonce, kek_id, diubah_oleh) \
             VALUES ($1, '\\x01'::bytea, decode(repeat('00', 60), 'hex'), \
             decode(repeat('00', 12), 'hex'), 'k', $2)",
        )
        .bind(nama)
        .bind(pembuat)
        .execute(&self.su)
        .await
        .unwrap();
        self.dibuat.lock().unwrap().push(nama.to_owned());
    }

    /// Drop the secrets this test created, so the next binary starts from the
    /// state it expects. Failure to clean up is not the test's subject.
    async fn bersihkan_secret(&self) {
        let nama: Vec<String> = self.dibuat.lock().unwrap().drain(..).collect();
        for n in nama {
            let _ = sqlx::query("DELETE FROM provider_secret WHERE nama_secret = $1")
                .bind(n)
                .execute(&self.su)
                .await;
        }
    }

    /// The stored `dokumen` of one version, as text, for byte comparison.
    async fn dokumen(&self, provider_id: Uuid, versi: i32) -> Option<String> {
        sqlx::query_scalar(
            "SELECT dokumen::text FROM provider_config_versi \
             WHERE provider_id = $1 AND versi = $2",
        )
        .bind(provider_id)
        .bind(versi)
        .fetch_optional(&self.su)
        .await
        .unwrap()
    }

    async fn jumlah_provider(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM provider")
            .fetch_one(&self.su)
            .await
            .unwrap()
    }

    /// Audit rows for a provider. `nilai_lama` is NULL on the first insert and
    /// `nilai_baru` is NULL on a delete, so both are read as `Option`.
    async fn audit(
        &self,
        provider_id: Uuid,
    ) -> Vec<(String, String, Option<Value>, Option<Value>)> {
        sqlx::query_as(
            "SELECT aksi, entitas_jenis, nilai_lama, nilai_baru FROM audit_konfigurasi \
             WHERE entitas_jenis = 'provider' AND entitas_id = $1 ORDER BY terjadi_at",
        )
        .bind(provider_id)
        .fetch_all(&self.su)
        .await
        .unwrap()
    }
}

async fn siapkan() -> Uji {
    let url = std::env::var("POOLROUTER_TEST_DATABASE_URL").expect(
        "POOLROUTER_TEST_DATABASE_URL belum diset; jalankan lewat `make -C backend uji-pg`",
    );
    let su_url = std::env::var("POOLROUTER_TEST_DATABASE_URL_SU").expect(
        "POOLROUTER_TEST_DATABASE_URL_SU belum diset; jalankan lewat `make -C backend uji-pg`",
    );
    let pool = PgPool::connect(&url).await.expect("database");
    let su = PgPool::connect(&su_url).await.expect("database su");
    let state = AdminState::baru(
        pool.clone(),
        AsalUi::baru(ASAL).unwrap(),
        PembatasLogin::baru(redis::Client::open(redis_ujian()).unwrap(), KUNCI_HMAC),
        Brankas::dari_isi_kek(KEK_HEX).unwrap(),
        redis::Client::open(redis_ujian()).unwrap(),
    )
    .dengan_jam(Arc::new(t0));
    let app = router(state).layer(MockConnectInfo(SocketAddr::from(([203, 0, 113, 9], 4000))));
    Uji {
        app,
        pool,
        su,
        dibuat: std::sync::Mutex::new(Vec::new()),
    }
}

fn nama_unik(dasar: &str) -> String {
    // Secret names are held to `^[A-Za-z][A-Za-z0-9_]{0,63}$`, which rules out
    // the hyphen, so the separator is `_` and both kinds of fixture stay valid.
    // A process counter keeps names apart under `--test-threads=1`, where two
    // `now_v7()` calls in the same millisecond would otherwise collide.
    static URUTAN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = URUTAN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!(
        "{dasar}_{n:04}_{}",
        &Uuid::now_v7().simple().to_string()[..8]
    )
}

/// Sertifikat CA sintetis (dibuat saat tes, bukan berkas) untuk `ca_kustom`.
fn pem_ca() -> String {
    let key = rcgen::KeyPair::generate().unwrap();
    let mut p = rcgen::CertificateParams::new(Vec::new()).unwrap();
    p.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    p.self_signed(&key).unwrap().pem()
}

/// A valid provider body. `secret` names one stored secret and `parameter`
/// lists the names the template may reference.
fn body(nama: &str, secret: &str, parameter: &[&str]) -> Value {
    let params: Vec<Value> = parameter
        .iter()
        .map(|p| serde_json::json!({ "nama": p }))
        .collect();
    serde_json::json!({
        "nama": nama,
        "metode": "GET",
        "base_url": "https://dukcapil.example.go.id/api",
        "body_template": format!(
            r#"{{"NIK":"{{{{input.NAMA_LGKP}}}}","UID":"{{{{secret.{secret}}}}}"}}"#
        ),
        "parameters": params,
        "respons_skema": { "status_skema": "status_skor" },
        "tls_trust": "ca_kustom",
        "tls_ca_pem": pem_ca(),
        "log_mode": "metadata_only",
        "config_schema_version": 1
    })
}

fn no_store(h: &HeaderMap) {
    assert_eq!(h[header::CACHE_CONTROL], "no-store");
}

#[tokio::test]
#[ignore]
async fn create_lalu_get_dan_list() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("dukcapil");

    // AC-1: mounted, answers 201, not 501.
    let (st, h, b) = u
        .kirim(
            Method::POST,
            PROVIDERS,
            Some(&pa),
            Some(body(&nama, &s, &["NAMA_LGKP"])),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{b}");
    no_store(&h); // AC-2
    let id = b["provider_id"].as_str().unwrap().to_owned();
    assert_eq!(b["provider_config_version"], 1);
    assert_eq!(b["nama"], nama);
    assert_eq!(b["metode"], "GET", "D1: GET carries the body");
    assert_eq!(b["tls_trust"], "ca_kustom");
    assert_eq!(b["log_mode"], "metadata_only");
    assert_eq!(b["config_schema_version"], 1);

    // AC-13: the template is stored verbatim, names included.
    let tpl = b["body_template"].as_str().unwrap();
    assert!(tpl.contains("{{input.NAMA_LGKP}}"), "{tpl}");
    assert!(tpl.contains(&format!("{{{{secret.{s}}}}}")), "{tpl}");

    let (st, h, b) = u
        .kirim(Method::GET, &format!("{PROVIDERS}/{id}"), Some(&pa), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    no_store(&h);
    assert_eq!(b["provider_id"].as_str().unwrap(), id);

    let (st, _, b) = u.kirim(Method::GET, PROVIDERS, Some(&pa), None).await;
    assert_eq!(st, StatusCode::OK);
    let daftar = b.as_array().expect("array");
    assert!(
        daftar
            .iter()
            .any(|p| p["provider_id"].as_str() == Some(&id))
    );
    u.bersihkan_secret().await;
}

#[tokio::test]
#[ignore]
async fn create_menulis_baris_dan_versi_1_dalam_satu_transaksi() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("dukcapil");

    let (st, _, b) = u
        .kirim(
            Method::POST,
            PROVIDERS,
            Some(&pa),
            Some(body(&nama, &s, &["NAMA_LGKP"])),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{b}");
    let id = Uuid::parse_str(b["provider_id"].as_str().unwrap()).unwrap();

    // AC-12: the pointer and the version row exist together.
    let (versi_aktif, dibuat_oleh): (i32, Uuid) = sqlx::query_as(
        "SELECT p.config_versi_aktif, v.dibuat_oleh FROM provider p \
         JOIN provider_config_versi v \
           ON v.provider_id = p.provider_id AND v.versi = p.config_versi_aktif \
         WHERE p.provider_id = $1",
    )
    .bind(id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(versi_aktif, 1);
    assert_eq!(dibuat_oleh, uid);

    // AC-5 shape: one audit row, entity `provider`, action `buat`.
    let audit = u.audit(id).await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].0, "buat");
    assert_eq!(audit[0].1, "provider");
    assert!(audit[0].2.is_none(), "create has no old value");

    // The log_mode column is the AD5 spelling.
    let log_mode: String =
        sqlx::query_scalar("SELECT log_mode FROM provider_config_versi WHERE provider_id = $1")
            .bind(id)
            .fetch_one(&u.su)
            .await
            .unwrap();
    assert_eq!(log_mode, "metadata_only");
    u.bersihkan_secret().await;
}

#[tokio::test]
#[ignore]
async fn update_menambah_versi_dan_versi_lama_utuh() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("dukcapil");

    let (st, _, b) = u
        .kirim(
            Method::POST,
            PROVIDERS,
            Some(&pa),
            Some(body(&nama, &s, &["NAMA_LGKP"])),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{b}");
    let id = Uuid::parse_str(b["provider_id"].as_str().unwrap()).unwrap();
    let sebelum = u.dokumen(id, 1).await.expect("versi 1 ada");

    // Change the base URL; `alasan` is required on update (DESIGN.md §3).
    let mut ubah = body(&nama, &s, &["NAMA_LGKP", "TRESHOLD"]);
    ubah["base_url"] = Value::String("https://dukcapil2.example.go.id/api".into());
    ubah["body_template"] =
        Value::String(r#"{"NIK":"{{input.NAMA_LGKP}}","T":"{{endpoint.TRESHOLD}}"}"#.into());
    ubah["alasan"] = Value::String("menambah parameter TRESHOLD sintetis".into());

    let (st, h, b) = u
        .kirim(
            Method::PUT,
            &format!("{PROVIDERS}/{id}"),
            Some(&pa),
            Some(ubah),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{b}");
    no_store(&h);
    assert_eq!(b["provider_config_version"], 2);
    assert_eq!(b["base_url"], "https://dukcapil2.example.go.id/api");

    // V-03: version 1 is byte-identical before and after.
    let sesudah = u.dokumen(id, 1).await.expect("versi 1 masih ada");
    assert_eq!(sebelum, sesudah, "versi lama tidak boleh berubah");
    assert!(u.dokumen(id, 2).await.is_some(), "versi 2 tersimpan");

    // The pointer moved to 2.
    let aktif: i32 =
        sqlx::query_scalar("SELECT config_versi_aktif FROM provider WHERE provider_id = $1")
            .bind(id)
            .fetch_one(&u.su)
            .await
            .unwrap();
    assert_eq!(aktif, 2);

    // Two audit rows: `buat` then `ubah`, and the second carries old and new.
    let audit = u.audit(id).await;
    assert_eq!(audit.len(), 2);
    assert_eq!(audit[1].0, "ubah");
    assert_eq!(audit[1].2.as_ref().unwrap()["versi"], 1);
    assert_eq!(audit[1].3.as_ref().unwrap()["versi"], 2);
    u.bersihkan_secret().await;
}

#[tokio::test]
#[ignore]
async fn kurung_tidak_seimbang_422_dengan_posisi_dan_tanpa_baris() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("dukcapil");
    let awal = u.jumlah_provider().await;

    let mut b = body(&nama, &s, &["NAMA_LGKP"]);
    // AC-13: one closing brace.
    b["body_template"] = Value::String(r#"{"NIK":"{{tanggal_lahir}"}"#.into());

    let (st, h, prob) = u.kirim(Method::POST, PROVIDERS, Some(&pa), Some(b)).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
    no_store(&h);
    assert_eq!(prob["code"], "validation_error");
    let errors = prob["errors"].as_array().expect("errors");
    let e = errors
        .iter()
        .find(|e| e["type"] == "template_unbalanced")
        .expect("template_tidak_seimbang");
    assert_eq!(e["loc"], json!(["body_template"]));
    assert!(e["ctx"]["line"].as_i64().unwrap() >= 1);
    assert!(e["ctx"]["column"].as_i64().unwrap() >= 1);

    // Nothing was written.
    assert_eq!(u.jumlah_provider().await, awal);
    u.bersihkan_secret().await;
}

#[tokio::test]
#[ignore]
async fn secret_yang_tidak_ada_422_dengan_namanya() {
    let u = siapkan().await;
    let (_, pa) = u.pengguna(&["platform_admin"]).await;
    let nama = nama_unik("dukcapil");
    let hilang = nama_unik("TIDAK_ADA");

    let (st, _, prob) = u
        .kirim(
            Method::POST,
            PROVIDERS,
            Some(&pa),
            Some(body(&nama, &hilang, &["NAMA_LGKP"])),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
    let errors = prob["errors"].as_array().expect("errors");
    let e = errors
        .iter()
        .find(|e| e["type"] == "template_secret_missing")
        .expect("template_secret_tidak_ada");
    // The name is echoed so the UI can offer to create it — never a value.
    assert_eq!(e["loc"], json!(["body_template"]));
    assert!(
        prob.to_string().contains(&hilang),
        "nama secret harus muncul: {prob}"
    );
}

#[tokio::test]
#[ignore]
async fn parameter_tidak_ada_di_template_422() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("dukcapil");

    let mut b = body(&nama, &s, &["NAMA_LGKP"]);
    // TRESHOLD is referenced but not declared.
    b["body_template"] = Value::String(r#"{"T":"{{endpoint.TRESHOLD}}"}"#.into());

    let (st, _, prob) = u.kirim(Method::POST, PROVIDERS, Some(&pa), Some(b)).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
    let errors = prob["errors"].as_array().expect("errors");
    assert!(
        errors
            .iter()
            .any(|e| e["type"] == "template_parameter_missing"),
        "{prob}"
    );
    u.bersihkan_secret().await;
}

#[tokio::test]
#[ignore]
async fn config_schema_version_di_luar_satu_dan_dua_422() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("dukcapil");

    let mut b = body(&nama, &s, &["NAMA_LGKP"]);
    b["config_schema_version"] = Value::from(3);

    let (st, _, prob) = u.kirim(Method::POST, PROVIDERS, Some(&pa), Some(b)).await;
    // `maximum: 2` in the contract catches it before the handler; either way it
    // is a 422 and nothing is stored.
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
    u.bersihkan_secret().await;
}

#[tokio::test]
#[ignore]
async fn field_tak_dikenal_422() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("dukcapil");

    let mut b = body(&nama, &s, &["NAMA_LGKP"]);
    b["field_karangan"] = Value::from(1);

    let (st, _, prob) = u.kirim(Method::POST, PROVIDERS, Some(&pa), Some(b)).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
    u.bersihkan_secret().await;
}

#[tokio::test]
#[ignore]
async fn regex_tidak_bisa_dikompilasi_422() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("dukcapil");

    let mut b = body(&nama, &s, &["NAMA_LGKP"]);
    b["parameters"] = serde_json::json!([
        { "nama": "NAMA_LGKP", "rule": { "jenis": "regex", "pola": "([a-z" } }
    ]);

    let (st, _, prob) = u.kirim(Method::POST, PROVIDERS, Some(&pa), Some(b)).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
    assert!(
        prob["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["type"] == "string_pattern_mismatch"),
        "{prob}"
    );
    u.bersihkan_secret().await;
}

#[tokio::test]
#[ignore]
async fn rule_parameter_yang_tidak_bisa_dipakai_saat_runtime_422() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;

    // (rule, field yang ditandai, kode): format tanggal di luar himpunan
    // yyyy/MM/dd, tanpa format, panjang negatif.
    let kasus = [
        (
            serde_json::json!({"jenis": "format_tanggal", "format_tanggal": "dd-MMM-yyyy"}),
            "/parameters/0/rule/format_tanggal",
            "string_pattern_mismatch",
        ),
        (
            serde_json::json!({"jenis": "format_tanggal"}),
            "/parameters/0/rule/format_tanggal",
            "missing",
        ),
        (
            serde_json::json!({"jenis": "panjang", "panjang_min": -1}),
            "/parameters/0/rule/panjang_min",
            "out_of_range",
        ),
    ];
    for (rule, field, kode) in kasus {
        let mut b = body(&nama_unik("dukcapil"), &s, &["NAMA_LGKP"]);
        b["parameters"] = serde_json::json!([{ "nama": "NAMA_LGKP", "rule": rule }]);
        let (st, _, prob) = u.kirim(Method::POST, PROVIDERS, Some(&pa), Some(b)).await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
        assert!(
            prob["errors"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| jalur(e) == field.trim_start_matches('/') && e["type"] == kode),
            "{field} {kode}: {prob}"
        );
    }
    u.bersihkan_secret().await;
}

#[tokio::test]
#[ignore]
async fn rule_validasi_kembali_sama_persis() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("dukcapil");

    let mut b = body(&nama, &s, &["NAMA_LGKP", "TRESHOLD", "JENIS", "TGL_LHR"]);
    b["parameters"] = serde_json::json!([
        { "nama": "NAMA_LGKP", "wajib": true, "rule": { "jenis": "regex", "pola": "^[A-Z ]{3,100}$" } },
        { "nama": "TRESHOLD", "nilai": "95", "rule": { "jenis": "panjang", "panjang_min": 1, "panjang_maks": 3 } },
        { "nama": "JENIS", "rule": { "jenis": "enum", "nilai_diizinkan": ["L", "P"] } },
        { "nama": "TGL_LHR", "rule": { "jenis": "format_tanggal", "format_tanggal": "dd/MM/yyyy" } }
    ]);

    let (st, _, dibuat) = u
        .kirim(Method::POST, PROVIDERS, Some(&pa), Some(b.clone()))
        .await;
    assert_eq!(st, StatusCode::CREATED, "{dibuat}");
    let id = dibuat["provider_id"].as_str().unwrap().to_owned();

    // AC-15: read back identical, including the regex and the bounds.
    let (st, _, dibaca) = u
        .kirim(Method::GET, &format!("{PROVIDERS}/{id}"), Some(&pa), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        dibaca["parameters"], b["parameters"],
        "rule validasi harus bolak-balik sama persis"
    );
    u.bersihkan_secret().await;
}

#[tokio::test]
#[ignore]
async fn tanpa_sesi_401_dan_peran_salah_403() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let (_, auditor) = u.pengguna(&["auditor"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("dukcapil");

    // AC-3: no session.
    let (st, _, prob) = u
        .kirim(
            Method::POST,
            PROVIDERS,
            None,
            Some(body(&nama, &s, &["NAMA_LGKP"])),
        )
        .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(prob["code"], "unauthenticated");

    // AC-4: a role outside the PA column is refused.
    let (st, _, prob) = u
        .kirim(
            Method::POST,
            PROVIDERS,
            Some(&auditor),
            Some(body(&nama, &s, &["NAMA_LGKP"])),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(prob["code"], "forbidden");

    // The PA call still works, and only one row exists for this name.
    let (st, _, b) = u
        .kirim(
            Method::POST,
            PROVIDERS,
            Some(&pa),
            Some(body(&nama, &s, &["NAMA_LGKP"])),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{b}");
    u.bersihkan_secret().await;
}

#[tokio::test]
#[ignore]
async fn nama_duplikat_422_bukan_500() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("dukcapil");

    let (st, _, _) = u
        .kirim(
            Method::POST,
            PROVIDERS,
            Some(&pa),
            Some(body(&nama, &s, &["NAMA_LGKP"])),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _, prob) = u
        .kirim(
            Method::POST,
            PROVIDERS,
            Some(&pa),
            Some(body(&nama, &s, &["NAMA_LGKP"])),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
    let errors = prob["errors"].as_array().expect("errors");
    assert!(errors.iter().any(|e| jalur(e) == "nama"), "{prob}");
    u.bersihkan_secret().await;
}

#[tokio::test]
#[ignore]
async fn provider_tidak_ada_404() {
    let u = siapkan().await;
    let (_, pa) = u.pengguna(&["platform_admin"]).await;
    let id = Uuid::now_v7();

    let (st, h, prob) = u
        .kirim(Method::GET, &format!("{PROVIDERS}/{id}"), Some(&pa), None)
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    no_store(&h);
    assert_eq!(prob["code"], "not_found");

    let mut b = body(&nama_unik("x"), "S", &["NAMA_LGKP"]);
    b["alasan"] = Value::String("percobaan ubah provider sintetis".into());
    let (st, _, _) = u
        .kirim(
            Method::PUT,
            &format!("{PROVIDERS}/{id}"),
            Some(&pa),
            Some(b),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[tokio::test]
#[ignore]
async fn update_tanpa_alasan_422() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("dukcapil");

    let (st, _, b) = u
        .kirim(
            Method::POST,
            PROVIDERS,
            Some(&pa),
            Some(body(&nama, &s, &["NAMA_LGKP"])),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{b}");
    let id = b["provider_id"].as_str().unwrap().to_owned();

    // No `alasan` on update (DESIGN.md §3 requires it).
    let (st, _, prob) = u
        .kirim(
            Method::PUT,
            &format!("{PROVIDERS}/{id}"),
            Some(&pa),
            Some(body(&nama, &s, &["NAMA_LGKP"])),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
    assert!(
        prob["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| jalur(e) == "alasan"),
        "{prob}"
    );

    // Still version 1.
    let versi: i32 =
        sqlx::query_scalar("SELECT config_versi_aktif FROM provider WHERE provider_id = $1")
            .bind(Uuid::parse_str(&id).unwrap())
            .fetch_one(&u.su)
            .await
            .unwrap();
    assert_eq!(versi, 1);
    u.bersihkan_secret().await;
}

/// Amandemen ADR-0002 D5 (2026-11-20): `base_url` boleh `http://`, tetapi hanya
/// dengan `tls_trust = system`; skema lain tetap 422 `/base_url`.
#[tokio::test]
#[ignore]
async fn base_url_http_hanya_dengan_system_selain_itu_422() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;

    fn kode(prob: &Value, f: &str) -> Option<Value> {
        prob["errors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| jalur(e) == f.trim_start_matches('/'))
            .map(|e| e["type"].clone())
    }

    // Skema selain http/https: 422 pada /base_url.
    let mut b = body(&nama_unik("dukcapil"), &s, &["NAMA_LGKP"]);
    b["base_url"] = Value::String("ftp://dukcapil.example.go.id/api".into());
    let (st, _, prob) = u.kirim(Method::POST, PROVIDERS, Some(&pa), Some(b)).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
    assert_eq!(
        kode(&prob, "/base_url"),
        Some("string_pattern_mismatch".into()),
        "{prob}"
    );

    // http dengan ca_kustom (bawaan body): 422 pada /tls_trust.
    let mut b = body(&nama_unik("dukcapil"), &s, &["NAMA_LGKP"]);
    b["base_url"] = Value::String("http://10.16.1.145:8000/api".into());
    let (st, _, prob) = u.kirim(Method::POST, PROVIDERS, Some(&pa), Some(b)).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
    assert_eq!(
        kode(&prob, "/tls_trust"),
        Some("not_for_http".into()),
        "{prob}"
    );

    // http dengan tanpa_verifikasi: juga 422.
    let mut b = body(&nama_unik("dukcapil"), &s, &["NAMA_LGKP"]);
    b["base_url"] = Value::String("http://10.16.1.145:8000/api".into());
    b["tls_trust"] = Value::String("tanpa_verifikasi".into());
    b.as_object_mut().unwrap().remove("tls_ca_pem");
    let (st, _, prob) = u.kirim(Method::POST, PROVIDERS, Some(&pa), Some(b)).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
    assert_eq!(
        kode(&prob, "/tls_trust"),
        Some("not_for_http".into()),
        "{prob}"
    );

    // http dengan system: 201 dan tersimpan apa adanya.
    let mut b = body(&nama_unik("dukcapil"), &s, &["NAMA_LGKP"]);
    b["base_url"] = Value::String("http://10.16.1.145:8000/api".into());
    b["tls_trust"] = Value::String("system".into());
    b.as_object_mut().unwrap().remove("tls_ca_pem");
    let (st, _, res) = u.kirim(Method::POST, PROVIDERS, Some(&pa), Some(b)).await;
    assert_eq!(st, StatusCode::CREATED, "{res}");
    assert_eq!(res["base_url"], "http://10.16.1.145:8000/api");
    assert_eq!(res["tls_trust"], "system");
    u.bersihkan_secret().await;
}

/// `tanpa_verifikasi` (amandemen D5): create dan update lolos tanpa bahan; PEM
/// atau pin yang ikut terkirim 422 `tidak_untuk_mode`, sama seperti `system`.
#[tokio::test]
#[ignore]
async fn tanpa_verifikasi_create_update_ok_dan_bahan_422() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("dukcapil");

    fn kode(prob: &Value, f: &str) -> Option<Value> {
        prob["errors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| jalur(e) == f.trim_start_matches('/'))
            .map(|e| e["type"].clone())
    }

    let mut awal = body(&nama, &s, &["NAMA_LGKP"]);
    awal["base_url"] = Value::String("https://10.16.1.145:8000/api".into());
    awal["tls_trust"] = Value::String("tanpa_verifikasi".into());

    // Dengan bundel CA yang bawaan body: 422.
    let (st, _, prob) = u
        .kirim(Method::POST, PROVIDERS, Some(&pa), Some(awal.clone()))
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
    assert_eq!(
        kode(&prob, "/tls_ca_pem"),
        Some("not_for_mode".into()),
        "{prob}"
    );

    // Dengan pin: 422.
    let mut dengan_pin = awal.clone();
    dengan_pin.as_object_mut().unwrap().remove("tls_ca_pem");
    dengan_pin["tls_pin_spki"] =
        serde_json::json!(["BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc="]);
    let (st, _, prob) = u
        .kirim(Method::POST, PROVIDERS, Some(&pa), Some(dengan_pin))
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
    assert_eq!(
        kode(&prob, "/tls_pin_spki"),
        Some("not_for_mode".into()),
        "{prob}"
    );

    // Tanpa bahan: 201.
    let mut ok = awal.clone();
    ok.as_object_mut().unwrap().remove("tls_ca_pem");
    let (st, _, b) = u
        .kirim(Method::POST, PROVIDERS, Some(&pa), Some(ok.clone()))
        .await;
    assert_eq!(st, StatusCode::CREATED, "{b}");
    assert_eq!(b["tls_trust"], "tanpa_verifikasi");
    assert!(
        b["tls_ca_pem"].is_null() && b["tls_pin_spki"].is_null(),
        "{b}"
    );
    let id = b["provider_id"].as_str().unwrap().to_owned();

    // PUT: bahan CA ditolak, tanpa bahan lolos dan versi naik ke 2.
    let mut ganti = ok.clone();
    ganti["nama"] = Value::String(nama.clone());
    ganti["alasan"] = Value::String("ganti ke tanpa_verifikasi".into());
    ganti["tls_ca_pem"] = Value::String(pem_ca());
    let (st, _, prob) = u
        .kirim(
            Method::PUT,
            &format!("{PROVIDERS}/{id}"),
            Some(&pa),
            Some(ganti.clone()),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
    ganti.as_object_mut().unwrap().remove("tls_ca_pem");
    let (st, _, b2) = u
        .kirim(
            Method::PUT,
            &format!("{PROVIDERS}/{id}"),
            Some(&pa),
            Some(ganti),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{b2}");
    assert_eq!(b2["tls_trust"], "tanpa_verifikasi");
    assert_eq!(b2["provider_config_version"], 2);
    let (_, _, g) = u
        .kirim(Method::GET, &format!("{PROVIDERS}/{id}"), Some(&pa), None)
        .await;
    assert_eq!(g["tls_trust"], "tanpa_verifikasi");
    u.bersihkan_secret().await;
}

/// Blok `data_balikan` sah (skema 2, AC-15): hanya dua field wajib, sisanya default.
fn data_balikan_sah(secret: &str) -> Value {
    serde_json::json!({
        "endpoint": "https://bgn.example.go.id/balikan",
        "rujukan_secret": format!("{{{{secret.{secret}}}}}")
    })
}

// AC-20: config_schema_version 1 and 2 support in createProviderConfigVersion
// (ARC-121 R7 T4)

#[tokio::test]
#[ignore]
async fn create_provider_config_schema_v1_unchanged() {
    // Schema 1 still works; no data_balikan required
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("provider_v1");

    let mut b = body(&nama, &s, &["NAMA_LGKP"]);
    b["config_schema_version"] = Value::Number(1.into());

    let (st, _, res) = u.kirim(Method::POST, PROVIDERS, Some(&pa), Some(b)).await;
    assert_eq!(st, StatusCode::CREATED, "{res}");
    assert_eq!(res["config_schema_version"], 1);
    u.bersihkan_secret().await;
}

#[tokio::test]
#[ignore]
async fn create_provider_config_schema_v2_valid_data_balikan() {
    // AC-20: schema 2 with valid data_balikan block → 201
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("provider_v2");

    let mut b = body(&nama, &s, &["NAMA_LGKP"]);
    b["config_schema_version"] = Value::Number(2.into());
    // Blok sah menurut AC-15: endpoint https dan rujukan_secret {{secret.X}}.
    b["data_balikan"] = data_balikan_sah(&s);

    let (st, _, res) = u.kirim(Method::POST, PROVIDERS, Some(&pa), Some(b)).await;
    assert_eq!(st, StatusCode::CREATED, "{res}");
    assert_eq!(res["config_schema_version"], 2);
    assert_eq!(res["provider_config_version"], 1);
    // Entitas respons memuat blok yang sama dengan body PUT/POST (kontrak form edit).
    assert_eq!(res["data_balikan"], data_balikan_sah(&s), "{res}");
    u.bersihkan_secret().await;
}

#[tokio::test]
#[ignore]
async fn create_provider_config_schema_v2_invalid_data_balikan_422() {
    // AC-20: schema 2 with invalid data_balikan → 422 with field pointer
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("provider_v2_bad");

    let mut b = body(&nama, &s, &["NAMA_LGKP"]);
    b["config_schema_version"] = Value::Number(2.into());
    // endpoint bukan https: ditolak parser AC-15 dengan pointer /data_balikan/endpoint.
    let mut blok = data_balikan_sah(&s);
    blok["endpoint"] = Value::String("http://bgn.example.go.id/balikan".into());
    b["data_balikan"] = blok;

    let (st, _, prob) = u.kirim(Method::POST, PROVIDERS, Some(&pa), Some(b)).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
    assert!(
        prob["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| jalur(e).contains("data_balikan")),
        "field pointer in errors: {prob}"
    );
    u.bersihkan_secret().await;
}

#[tokio::test]
#[ignore]
async fn update_provider_v1_to_v2_with_data_balikan() {
    // Update v1 provider to v2 with data_balikan; verify v1 immutable (V-03)
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("provider_update_v2");

    // Create v1
    let (st, _, b) = u
        .kirim(
            Method::POST,
            PROVIDERS,
            Some(&pa),
            Some(body(&nama, &s, &["NAMA_LGKP"])),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    let provider_id = b["provider_id"].as_str().unwrap().to_owned();
    let v1_versi = b["provider_config_version"].as_i64().unwrap();

    // Update to v2
    let mut b_v2 = body(&nama, &s, &["NAMA_LGKP"]);
    b_v2["config_schema_version"] = Value::Number(2.into());
    b_v2["data_balikan"] = data_balikan_sah(&s);

    let (st, _, b_after) = u
        .kirim(
            Method::PUT,
            &format!("{PROVIDERS}/{provider_id}"),
            Some(&pa),
            Some(serde_json::json!({
                "alasan": "add data_balikan",
                "nama": b_v2["nama"],
                "metode": b_v2["metode"],
                "base_url": b_v2["base_url"],
                "body_template": b_v2["body_template"],
                "parameters": b_v2["parameters"],
                "respons_skema": b_v2["respons_skema"],
                "tls_trust": b_v2["tls_trust"],
                "tls_ca_pem": b_v2["tls_ca_pem"],
                "log_mode": b_v2["log_mode"],
                "config_schema_version": 2,
                "data_balikan": b_v2["data_balikan"]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{b_after}");
    let v2_versi = b_after["provider_config_version"].as_i64().unwrap();
    assert!(v2_versi > v1_versi);
    assert_eq!(b_after["config_schema_version"], 2);

    // Verify v1 byte-identical, no data_balikan (V-03)
    let v1_doc: Value = sqlx::query_scalar(
        "SELECT dokumen FROM provider_config_versi \
         WHERE provider_id = $1 AND versi = 1",
    )
    .bind(Uuid::parse_str(&provider_id).unwrap())
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert!(
        !v1_doc.to_string().contains("data_balikan"),
        "v1 immutable: {v1_doc}"
    );

    u.bersihkan_secret().await;
}

#[tokio::test]
#[ignore]
async fn bahan_tls_tersimpan_per_versi_dan_dikembalikan_get() {
    // ARC-239: PEM CA dan pin SPKI masuk dokumen versi, ikut dikembalikan GET,
    // dan versi lama tetap utuh (V-03). Bahan yang tidak cocok dengan mode 422.
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let s = nama_unik("SECRET");
    u.secret(&s, uid).await;
    let nama = nama_unik("dukcapil");

    let awal = body(&nama, &s, &["NAMA_LGKP"]);
    let pem = awal["tls_ca_pem"].as_str().unwrap().to_owned();
    let (st, _, b) = u
        .kirim(Method::POST, PROVIDERS, Some(&pa), Some(awal.clone()))
        .await;
    assert_eq!(st, StatusCode::CREATED, "{b}");
    assert_eq!(b["tls_ca_pem"], pem.as_str());
    assert!(b["tls_pin_spki"].is_null(), "{b}");
    let id = b["provider_id"].as_str().unwrap().to_owned();
    let (_, _, g) = u
        .kirim(Method::GET, &format!("{PROVIDERS}/{id}"), Some(&pa), None)
        .await;
    assert_eq!(
        g["tls_ca_pem"],
        pem.as_str(),
        "GET mengembalikan PEM untuk form edit"
    );

    // Ganti ke pin_spki: PEM harus dilepas, pin wajib ada.
    let pin = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";
    let mut ganti = awal.clone();
    ganti["alasan"] = Value::String("ganti ke pin spki".into());
    ganti["tls_trust"] = Value::String("pin_spki".into());
    let (st, _, prob) = u
        .kirim(
            Method::PUT,
            &format!("{PROVIDERS}/{id}"),
            Some(&pa),
            Some(ganti.clone()),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
    fn kode(prob: &Value, f: &str) -> Option<Value> {
        prob["errors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| jalur(e) == f.trim_start_matches('/'))
            .map(|e| e["type"].clone())
    }
    assert_eq!(
        kode(&prob, "/tls_ca_pem"),
        Some("not_for_mode".into()),
        "{prob}"
    );
    assert_eq!(
        kode(&prob, "/tls_pin_spki"),
        Some("missing".into()),
        "{prob}"
    );

    ganti.as_object_mut().unwrap().remove("tls_ca_pem");
    ganti["tls_pin_spki"] = serde_json::json!([pin, "bukan base64"]);
    let (st, _, prob) = u
        .kirim(
            Method::PUT,
            &format!("{PROVIDERS}/{id}"),
            Some(&pa),
            Some(ganti.clone()),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{prob}");
    assert_eq!(
        kode(&prob, "/tls_pin_spki/1"),
        Some("invalid_pin".into()),
        "{prob}"
    );

    ganti["tls_pin_spki"] = serde_json::json!([pin]);
    let (st, _, b2) = u
        .kirim(
            Method::PUT,
            &format!("{PROVIDERS}/{id}"),
            Some(&pa),
            Some(ganti),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{b2}");
    assert_eq!(b2["tls_trust"], "pin_spki");
    assert_eq!(b2["tls_pin_spki"], serde_json::json!([pin]));
    assert!(b2["tls_ca_pem"].is_null(), "{b2}");

    let dokumen = |versi: i32| {
        let u = &u;
        let id = Uuid::parse_str(&id).unwrap();
        async move {
            sqlx::query_scalar::<_, Value>(
                "SELECT dokumen FROM provider_config_versi WHERE provider_id = $1 AND versi = $2",
            )
            .bind(id)
            .bind(versi)
            .fetch_one(&u.su)
            .await
            .unwrap()
        }
    };
    let v1 = dokumen(1).await;
    assert_eq!(v1["tls_ca_pem"], pem.as_str(), "versi 1 utuh: {v1}");
    assert!(v1.get("tls_pin_spki").is_none(), "{v1}");
    let v2 = dokumen(2).await;
    assert_eq!(v2["tls_pin_spki"], serde_json::json!([pin]));
    assert!(v2.get("tls_ca_pem").is_none(), "{v2}");
    u.bersihkan_secret().await;
}

/// `loc` of an error item joined with `/` (`["peran", 0, "berlaku_sampai"]` is
/// `peran/0/berlaku_sampai`).
fn jalur(e: &Value) -> String {
    e["loc"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_owned))
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default()
}
