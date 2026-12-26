//! Upstream pool, downstream pool, dan quota tracker lewat HTTP terhadap
//! PostgreSQL asli (ARC-53; AC-1..AC-5, AC-7, AC-16..AC-18). Dijalankan oleh
//! `make -C backend uji-pg`; `#[ignore]` karena butuh
//! `POOLROUTER_TEST_DATABASE_URL`.
//!
//! Router yang diuji adalah router admin produksi (`admin::sesi::router`) dengan
//! cookie sesi dan `Origin` asli, terhubung sebagai `pr_admin_api`. Fixture dan
//! pemeriksaan tabel memakai URL superuser. Semua nilai sintetis.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::{DateTime, TimeZone, Utc};
use poolrouter_core::admin::sesi_store::SesiStore;
use poolrouter_core::admin::{AsalUi, TokenSesi};
use poolrouter_core::kuota::sumber_pg::ParameterDispatch;
use poolrouter_core::secret::Brankas;
use poolrouter_webserver::admin::pembatas::PembatasLogin;
use poolrouter_webserver::admin::sesi::{AdminState, COOKIE_SESI, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const ASAL: &str = "https://ui.example.test";
const KEK_HEX: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const KUNCI_HMAC: &[u8] = b"kunci-hmac-sintetis-untuk-uji";
const UPSTREAM: &str = "/admin/v1/upstream-pools";
const DOWNSTREAM: &str = "/admin/v1/downstream-pools";
const ALASAN: &str = "Penyesuaian kuota uji sintetis";

fn env(nama: &str) -> String {
    std::env::var(nama)
        .unwrap_or_else(|_| panic!("{nama} belum diset; jalankan lewat `make -C backend uji-pg`"))
}

/// 2026-11-05 09:00 UTC = 16:00 WIB.
fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 5, 9, 0, 0).unwrap()
}

struct Uji {
    app: Router,
    pool: PgPool,
    su: PgPool,
}

async fn siapkan() -> Uji {
    let pool = PgPool::connect(&env("POOLROUTER_TEST_DATABASE_URL"))
        .await
        .expect("database");
    let su = PgPool::connect(&env("POOLROUTER_TEST_DATABASE_URL_SU"))
        .await
        .expect("database su");
    let redis = env("POOLROUTER_TEST_REDIS");
    let state = AdminState::baru(
        pool.clone(),
        AsalUi::baru(ASAL).unwrap(),
        PembatasLogin::baru(redis::Client::open(redis.clone()).unwrap(), KUNCI_HMAC),
        Brankas::dari_isi_kek(KEK_HEX).unwrap(),
        redis::Client::open(redis).unwrap(),
    )
    .dengan_jam(Arc::new(t0));
    let app = router(state).layer(MockConnectInfo(SocketAddr::from(([203, 0, 113, 9], 4000))));
    Uji { app, pool, su }
}

fn nama_unik(dasar: &str) -> String {
    format!("{dasar}-{}", Uuid::now_v7().simple())
}

impl Uji {
    async fn kirim_dari(
        &self,
        method: Method,
        path: &str,
        cookie: Option<&str>,
        asal: &str,
        body: Option<Value>,
    ) -> (StatusCode, HeaderMap, Value) {
        let mut req = Request::builder().method(method.clone()).uri(path);
        if let Some(c) = cookie {
            req = req.header(header::COOKIE, c);
        }
        if method != Method::GET {
            req = req.header(header::ORIGIN, asal);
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

    async fn kirim(
        &self,
        method: Method,
        path: &str,
        cookie: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let (s, h, b) = self
            .kirim_dari(method, path, Some(cookie), ASAL, body)
            .await;
        assert_eq!(
            h.get(header::CACHE_CONTROL).map(|v| v.to_str().unwrap()),
            Some("no-store"),
            "AC-2: setiap respons no-store"
        );
        (s, b)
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

    async fn pengguna(&self, peran: &str) -> (Uuid, String) {
        let uid = Uuid::now_v7();
        self.user(uid).await;
        let (pengaju, penyetuju) = if matches!(peran, "auditor" | "operator") {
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
        .bind(peran)
        .bind(pengaju)
        .bind(penyetuju)
        .execute(&self.pool)
        .await
        .unwrap();
        let token = TokenSesi::baru();
        SesiStore::baru(self.pool.clone())
            .terbitkan(uid, &token.hash(), Some("uji"), t0())
            .await
            .unwrap();
        (uid, format!("{COOKIE_SESI}={}", token.sebagai_b64()))
    }

    /// Provider berversi tanpa NIK wajib (supaya fixture log tidak butuh NIK).
    async fn provider(&self, pembuat: Uuid) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO provider (provider_id, nama, wajib_log_nik, config_versi_aktif) \
             VALUES ($1, $2, false, 1)",
        )
        .bind(id)
        .bind(nama_unik("prov"))
        .execute(&self.su)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO provider_config_versi (provider_id, versi, config_schema_version, \
             log_mode, dokumen, dibuat_oleh) VALUES ($1, 1, 1, 'metadata_only', $2, $3)",
        )
        .bind(id)
        // Dokumen lengkap: `listProviders` membaca setiap provider di database
        // bersama, jadi fixture tidak boleh memakai dokumen yang tidak terbaca.
        .bind(json!({
            "metode": "POST", "base_url": "https://prov.example.test",
            "body_template": "{}", "parameters": [], "respons_skema": {},
            "tls_trust": "system", "log_mode": "metadata_only"
        }))
        .bind(pembuat)
        .execute(&self.su)
        .await
        .unwrap();
        id
    }

    async fn audit_konfigurasi(&self, jenis: &str, id: Uuid) -> Vec<(String, Option<String>)> {
        sqlx::query_as(
            "SELECT aksi, alasan FROM audit_konfigurasi \
             WHERE entitas_jenis = $1 AND entitas_id = $2 ORDER BY terjadi_at",
        )
        .bind(jenis)
        .bind(id)
        .fetch_all(&self.su)
        .await
        .unwrap()
    }

    async fn jumlah_ditolak(&self, uid: Uuid) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM audit_akses \
             WHERE pengguna_id = $1 AND aksi = 'akses_ditolak' AND hasil = 'ditolak'",
        )
        .bind(uid)
        .fetch_one(&self.su)
        .await
        .unwrap()
    }
}

fn body_upstream(provider: Uuid) -> Value {
    json!({
        "provider_id": provider,
        "kuota_harian": 1000,
        "rate_limit_per_jam": 3600,
        "porsi_sync": 0.2,
        "margin_kuota": 0.01,
        "batas_percobaan": 3,
        "retry_backoff_base_detik": 5,
        "retry_backoff_cap_detik": 300,
        "retry_rasio": 0.1,
        "retry_min_per_jam": 20,
        "jendela_kuota": "bergulir_24j",
        "reset_kuota_jam": 0,
        "reset_kuota_zona": "Asia/Jakarta",
        "jeda_min": 100,
        "jeda_maks": 500,
        "ambang_berdampingan": 4
    })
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

fn kode_error(b: &Value) -> Vec<(String, String)> {
    b["errors"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|e| (jalur(e), e["type"].as_str().unwrap_or_default().to_owned()))
                .collect()
        })
        .unwrap_or_default()
}

async fn buat_upstream(u: &Uji, cookie: &str, provider: Uuid) -> Uuid {
    let (s, b) = u
        .kirim(
            Method::POST,
            UPSTREAM,
            cookie,
            Some(body_upstream(provider)),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    b["upstream_pool_id"].as_str().unwrap().parse().unwrap()
}

#[tokio::test]
#[ignore = "butuh PostgreSQL; jalankan lewat `make -C backend uji-pg`"]
async fn upstream_crud_menyimpan_semua_field_dan_satu_audit_per_tulis() {
    let u = siapkan().await;
    let (pa, c) = u.pengguna("platform_admin").await;
    let provider = u.provider(pa).await;

    let (s, b) = u
        .kirim(Method::POST, UPSTREAM, &c, Some(body_upstream(provider)))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    let id: Uuid = b["upstream_pool_id"].as_str().unwrap().parse().unwrap();
    for (k, v) in body_upstream(provider).as_object().unwrap() {
        assert_eq!(&b[k], v, "field {k} kembali persis");
    }
    assert_eq!(b["aktif"], true);

    // Kunci dispatcher (ARC-70) ikut terisi, jadi pool bisa langsung dipakai.
    let parameter: Value = sqlx::query_scalar(
        "SELECT parameter_dispatch FROM upstream_pool WHERE upstream_pool_id = $1",
    )
    .bind(id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    let d = ParameterDispatch::dari_json(&parameter).unwrap();
    assert_eq!(d.maks_konkurensi, 4);
    assert!(
        d.jendela_rate
            .iter()
            .any(|j| j.jenis == "tph" && j.t_mikro == 1_000_000)
    );

    let (s, g) = u
        .kirim(Method::GET, &format!("{UPSTREAM}/{id}"), &c, None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(g, b, "GET sama dengan respons create");
    let (s, daftar) = u.kirim(Method::GET, UPSTREAM, &c, None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        daftar
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["upstream_pool_id"] == b["upstream_pool_id"])
    );

    let mut ubah = body_upstream(provider);
    ubah["kuota_harian"] = json!(2000);
    ubah["alasan"] = json!(ALASAN);
    let (s, b2) = u
        .kirim(Method::PUT, &format!("{UPSTREAM}/{id}"), &c, Some(ubah))
        .await;
    assert_eq!(s, StatusCode::OK, "{b2}");
    assert_eq!(b2["kuota_harian"], 2000);

    let audit = u.audit_konfigurasi("upstream_pool", id).await;
    assert_eq!(audit.len(), 2, "AC-5: satu baris per tulis");
    assert_eq!(audit[0].0, "buat");
    assert_eq!(audit[1], ("ubah".to_owned(), Some(ALASAN.to_owned())));

    let (s, _) = u
        .kirim(
            Method::GET,
            &format!("{UPSTREAM}/{}", Uuid::now_v7()),
            &c,
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

/// ADR-0014 D1: an upstream pool (an account) has a name an admin can set. Without `nama` a create keeps
/// the old `upstream-<id>`; an update without `nama` keeps the stored name; a taken name is 422.
#[tokio::test]
#[ignore = "butuh PostgreSQL; jalankan lewat `make -C backend uji-pg`"]
async fn upstream_nama_dibaca_dipertahankan_dan_unik() {
    let u = siapkan().await;
    let (pa, c) = u.pengguna("platform_admin").await;
    let provider = u.provider(pa).await;

    let nama = nama_unik("akun-a");
    let mut body = body_upstream(provider);
    body["nama"] = json!(nama);
    let (s, b) = u
        .kirim(Method::POST, UPSTREAM, &c, Some(body.clone()))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    assert_eq!(b["nama"], nama.as_str());
    let id: Uuid = b["upstream_pool_id"].as_str().unwrap().parse().unwrap();
    let (_, g) = u
        .kirim(Method::GET, &format!("{UPSTREAM}/{id}"), &c, None)
        .await;
    assert_eq!(g["nama"], nama.as_str());

    // Without `nama` a create keeps the generated name.
    let tanpa = buat_upstream(&u, &c, provider).await;
    let (_, g) = u
        .kirim(Method::GET, &format!("{UPSTREAM}/{tanpa}"), &c, None)
        .await;
    assert_eq!(g["nama"], format!("upstream-{tanpa}").as_str());

    // An update without `nama` keeps it; with `nama` it renames.
    let mut ubah = body_upstream(provider);
    ubah["alasan"] = json!(ALASAN);
    let (s, b) = u
        .kirim(
            Method::PUT,
            &format!("{UPSTREAM}/{id}"),
            &c,
            Some(ubah.clone()),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(
        b["nama"],
        nama.as_str(),
        "PUT tanpa nama mempertahankan nama"
    );
    let baru = nama_unik("akun-b");
    ubah["nama"] = json!(baru);
    let (s, b) = u
        .kirim(
            Method::PUT,
            &format!("{UPSTREAM}/{id}"),
            &c,
            Some(ubah.clone()),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["nama"], baru.as_str());

    // A taken name is 422 `sudah_dipakai`, on create and on update; the stored name is untouched.
    let mut ganda = body_upstream(provider);
    ganda["nama"] = json!(baru);
    let (s, b) = u.kirim(Method::POST, UPSTREAM, &c, Some(ganda)).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert_eq!(
        kode_error(&b),
        [("nama".to_owned(), "already_exists".to_owned())]
    );
    let mut bentrok = body_upstream(provider);
    bentrok["alasan"] = json!(ALASAN);
    bentrok["nama"] = json!(baru);
    let (s, b) = u
        .kirim(
            Method::PUT,
            &format!("{UPSTREAM}/{tanpa}"),
            &c,
            Some(bentrok),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert_eq!(
        kode_error(&b),
        [("nama".to_owned(), "already_exists".to_owned())]
    );
    let (_, g) = u
        .kirim(Method::GET, &format!("{UPSTREAM}/{tanpa}"), &c, None)
        .await;
    assert_eq!(g["nama"], format!("upstream-{tanpa}").as_str());

    // 1..=200 characters after trimming.
    for (nilai, kode) in [
        ("", "missing"),
        ("   ", "missing"),
        (&"x".repeat(201), "out_of_range"),
    ] {
        let mut jelek = body_upstream(provider);
        jelek["nama"] = json!(nilai);
        let (s, b) = u.kirim(Method::POST, UPSTREAM, &c, Some(jelek)).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
        assert_eq!(
            kode_error(&b),
            [("nama".to_owned(), kode.to_owned())],
            "{nilai:?}"
        );
    }
}

/// A provider change that would give a multi-route downstream pool two providers is refused at commit by
/// `tg_rute_satu_provider` (SQLSTATE 23000); the admin API answers 422 `provider_berbeda`, not 503.
#[tokio::test]
#[ignore = "butuh PostgreSQL; jalankan lewat `make -C backend uji-pg`"]
async fn upstream_ganti_provider_pada_pool_multi_rute_422_provider_berbeda() {
    let u = siapkan().await;
    let (pa, c) = u.pengguna("platform_admin").await;
    let p1 = u.provider(pa).await;
    let p2 = u.provider(pa).await;
    let a = buat_upstream(&u, &c, p1).await;
    let b = buat_upstream(&u, &c, p1).await;
    let dp = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO downstream_pool (downstream_pool_id, nama, prioritas) VALUES ($1, $2, 1)",
    )
    .bind(dp)
    .bind(nama_unik("dp"))
    .execute(&u.su)
    .await
    .unwrap();
    for up in [a, b] {
        sqlx::query("INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) VALUES ($1, $2)")
            .bind(dp)
            .bind(up)
            .execute(&u.su)
            .await
            .unwrap();
    }
    let mut ubah = body_upstream(p2);
    ubah["alasan"] = json!(ALASAN);
    let (s, body) = u
        .kirim(Method::PUT, &format!("{UPSTREAM}/{a}"), &c, Some(ubah))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        kode_error(&body),
        [("provider_id".to_owned(), "provider_mismatch".to_owned())]
    );
    let (_, g) = u
        .kirim(Method::GET, &format!("{UPSTREAM}/{a}"), &c, None)
        .await;
    assert_eq!(g["provider_id"], p1.to_string().as_str(), "tidak berubah");
}

#[tokio::test]
#[ignore = "butuh PostgreSQL; jalankan lewat `make -C backend uji-pg`"]
async fn upstream_422_mengumpulkan_semua_galat_tanpa_menulis() {
    let u = siapkan().await;
    let (pa, c) = u.pengguna("platform_admin").await;
    let provider = u.provider(pa).await;
    let id = buat_upstream(&u, &c, provider).await;

    // PUT penggantian penuh: field yang hilang 422, bukan nilai bawaan (AC-16).
    let mut kurang = body_upstream(provider);
    kurang.as_object_mut().unwrap().remove("jeda_min");
    kurang.as_object_mut().unwrap().remove("margin_kuota");
    kurang["alasan"] = json!(ALASAN);
    let (s, b) = u
        .kirim(Method::PUT, &format!("{UPSTREAM}/{id}"), &c, Some(kurang))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let e = kode_error(&b);
    assert!(e.contains(&("jeda_min".into(), "missing".into())), "{e:?}");
    assert!(
        e.contains(&("margin_kuota".into(), "missing".into())),
        "{e:?}"
    );

    // Batas KP-01, batas silang, zona, kalender tanpa alasan, provider tak ada.
    let mut salah = body_upstream(Uuid::now_v7());
    salah["porsi_sync"] = json!(1.5);
    salah["jeda_maks"] = json!(50);
    salah["jendela_kuota"] = json!("kalender");
    salah["reset_kuota_zona"] = json!("Europe/Berlin");
    let (s, b) = u.kirim(Method::POST, UPSTREAM, &c, Some(salah)).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert_eq!(b["code"], "validation_error");
    let e = kode_error(&b);
    for harap in [
        ("porsi_sync", "out_of_range"),
        ("jeda_maks", "out_of_range"),
        ("reset_kuota_zona", "string_pattern_mismatch"),
        ("alasan", "missing"),
        ("provider_id", "does_not_exist"),
    ] {
        assert!(
            e.contains(&(harap.0.into(), harap.1.into())),
            "{harap:?} {e:?}"
        );
    }
    assert!(
        !b.to_string().contains("Europe/Berlin"),
        "AC-7: nilai input tidak dikembalikan"
    );

    // Field tak dikenal.
    let mut asing = body_upstream(provider);
    asing["mode"] = json!("sync");
    let (s, b) = u.kirim(Method::POST, UPSTREAM, &c, Some(asing)).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(kode_error(&b).contains(&("mode".into(), "extra_forbidden".into())));

    assert_eq!(
        u.audit_konfigurasi("upstream_pool", id).await.len(),
        1,
        "422 tidak menulis audit"
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL; jalankan lewat `make -C backend uji-pg`"]
async fn reset_kuota_dijadwalkan_ke_akhir_periode_berjalan() {
    let u = siapkan().await;
    let (pa, c) = u.pengguna("platform_admin").await;
    let provider = u.provider(pa).await;
    let id = buat_upstream(&u, &c, provider).await;

    let mut ubah = body_upstream(provider);
    ubah["reset_kuota_jam"] = json!(6);
    ubah["alasan"] = json!(ALASAN);
    let (s, b) = u
        .kirim(
            Method::PUT,
            &format!("{UPSTREAM}/{id}"),
            &c,
            Some(ubah.clone()),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(
        b["reset_kuota_jam"], 6,
        "GET/PUT melaporkan aturan terjadwal"
    );
    // t0 = 16:00 WIB; periode reset 00:00 WIB berakhir 2026-11-06 00:00 WIB.
    let akhir = Utc.with_ymd_and_hms(2026, 11, 5, 17, 0, 0).unwrap();
    assert_eq!(
        kolom_reset(&u.su, id).await,
        (
            "00:00:00".to_owned(),
            Some("06:00:00".to_owned()),
            Some(akhir)
        ),
        "KP-02: aturan aktif tetap sampai akhir periode"
    );

    // PUT ulang body yang sama tidak menggeser jadwal.
    let (s, _) = u
        .kirim(Method::PUT, &format!("{UPSTREAM}/{id}"), &c, Some(ubah))
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(kolom_reset(&u.su, id).await.2, Some(akhir));

    // Kembali ke aturan aktif membatalkan jadwal.
    let mut balik = body_upstream(provider);
    balik["alasan"] = json!(ALASAN);
    let (s, _) = u
        .kirim(Method::PUT, &format!("{UPSTREAM}/{id}"), &c, Some(balik))
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        kolom_reset(&u.su, id).await,
        ("00:00:00".to_owned(), None, None)
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL; jalankan lewat `make -C backend uji-pg`"]
async fn sesi_origin_dan_peran_dijaga() {
    let u = siapkan().await;
    let (pa, c) = u.pengguna("platform_admin").await;
    let provider = u.provider(pa).await;

    let (s, h, b) = u.kirim_dari(Method::GET, UPSTREAM, None, ASAL, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert_eq!(b["code"], "unauthenticated");
    assert_eq!(h.get(header::CACHE_CONTROL).unwrap(), "no-store");

    let (s, _, b) = u
        .kirim_dari(
            Method::POST,
            UPSTREAM,
            Some(&c),
            "https://asing.example.test",
            Some(body_upstream(provider)),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert_eq!(b["code"], "invalid_origin");

    let (op, c_op) = u.pengguna("operator").await;
    let sebelum = u.jumlah_ditolak(op).await;
    for (method, path, body) in [
        (Method::POST, UPSTREAM, Some(body_upstream(provider))),
        (Method::GET, DOWNSTREAM, None),
    ] {
        let (s, b) = u.kirim(method, path, &c_op, body).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{path}");
        assert_eq!(b["code"], "forbidden");
    }
    assert_eq!(
        u.jumlah_ditolak(op).await,
        sebelum + 2,
        "AC-4: satu baris per penolakan"
    );

    // ADR-0011: MFA is optional; a platform admin without an MFA stamp is not refused here.
    let (_, c2) = u.pengguna("platform_admin").await;
    let (s, b) = u.kirim(Method::GET, UPSTREAM, &c2, None).await;
    assert_eq!(s, StatusCode::OK, "{b}");
}

/// Aturan reset aktif, aturan terjadwal, dan saat berlakunya.
async fn kolom_reset(su: &PgPool, id: Uuid) -> (String, Option<String>, Option<DateTime<Utc>>) {
    sqlx::query_as(
        "SELECT reset_kuota_jam::text, reset_kuota_jam_berikut::text, reset_kuota_berlaku_mulai \
         FROM upstream_pool WHERE upstream_pool_id = $1",
    )
    .bind(id)
    .fetch_one(su)
    .await
    .unwrap()
}

fn body_downstream(nama: &str, upstream: Uuid) -> Value {
    json!({ "nama": nama, "upstream_pool_ids": [upstream] })
}

#[tokio::test]
#[ignore = "butuh PostgreSQL; jalankan lewat `make -C backend uji-pg`"]
async fn downstream_crud_rute_dan_alokasi_dalam_kuota() {
    let u = siapkan().await;
    let (pa, c) = u.pengguna("platform_admin").await;
    let provider = u.provider(pa).await;
    // kuota 1000, margin 0,01: kuota efektif 990.
    let upstream = buat_upstream(&u, &c, provider).await;

    let nama_a = nama_unik("dp-a");
    let mut a = body_downstream(&nama_a, upstream);
    a["alokasi_jenis"] = json!("exact");
    a["alokasi_nilai"] = json!(600);
    a["sifat"] = json!("reserved");
    let (s, b) = u.kirim(Method::POST, DOWNSTREAM, &c, Some(a)).await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    let id_a: Uuid = b["downstream_pool_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(b["prioritas"], 1);
    assert_eq!(b["ttl_antrean_detik"], 86_400);
    assert_eq!(b["upstream_pool_ids"], json!([upstream]));
    assert_eq!(b["alokasi_nilai"], 600.0);
    assert_eq!(b["boleh_pinjam"], false);

    // 600 + 400 > 990: ditolak 422 dengan batas = kelebihan, tanpa baris.
    let nama_b = nama_unik("dp-b");
    let mut lebih = body_downstream(&nama_b, upstream);
    lebih["alokasi_jenis"] = json!("exact");
    lebih["alokasi_nilai"] = json!(400);
    lebih["sifat"] = json!("shareable");
    let (s, b) = u
        .kirim(Method::POST, DOWNSTREAM, &c, Some(lebih.clone()))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert_eq!(b["errors"][0]["type"], "allocation_exceeded");
    assert_eq!(b["errors"][0]["ctx"]["limit"], 10.0);
    let ada: i64 = sqlx::query_scalar("SELECT count(*) FROM downstream_pool WHERE nama = $1")
        .bind(&nama_b)
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert_eq!(ada, 0, "422 menggulung balik seluruh transaksi");

    lebih["alokasi_nilai"] = json!(390);
    let (s, b) = u.kirim(Method::POST, DOWNSTREAM, &c, Some(lebih)).await;
    assert_eq!(s, StatusCode::CREATED, "{b}");

    // Nama ganda dan lebih dari satu upstream pool.
    let (s, b) = u
        .kirim(
            Method::POST,
            DOWNSTREAM,
            &c,
            Some(body_downstream(&nama_a, upstream)),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        kode_error(&b),
        vec![("nama".to_owned(), "already_exists".to_owned())]
    );
    let (s, b) = u
        .kirim(
            Method::POST,
            DOWNSTREAM,
            &c,
            Some(json!({ "nama": nama_unik("dp-c"), "upstream_pool_ids": [upstream, upstream] })),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(kode_error(&b).contains(&("upstream_pool_ids".into(), "invalid_count".into())));
    let (s, b) = u
        .kirim(
            Method::POST,
            DOWNSTREAM,
            &c,
            Some(json!({ "nama": nama_unik("dp-d"), "upstream_pool_ids": [upstream], "prioritas": 2 })),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "prioritas hanya baca");
    assert!(kode_error(&b).contains(&("prioritas".into(), "extra_forbidden".into())));

    // Update: alasan wajib, lalu ganti ke persen.
    let mut ubah = body_downstream(&nama_a, upstream);
    ubah["alokasi_jenis"] = json!("persen");
    ubah["alokasi_nilai"] = json!(10);
    ubah["sifat"] = json!("shareable");
    ubah["boleh_pinjam"] = json!(true);
    let (s, b) = u
        .kirim(
            Method::PUT,
            &format!("{DOWNSTREAM}/{id_a}"),
            &c,
            Some(ubah.clone()),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(kode_error(&b).contains(&("alasan".into(), "missing".into())));
    ubah["alasan"] = json!(ALASAN);
    let (s, b) = u
        .kirim(Method::PUT, &format!("{DOWNSTREAM}/{id_a}"), &c, Some(ubah))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["alokasi_jenis"], "persen");
    assert_eq!(b["boleh_pinjam"], true);
    let (s, g) = u
        .kirim(Method::GET, &format!("{DOWNSTREAM}/{id_a}"), &c, None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(g, b);

    // Kuota upstream yang turun di bawah alokasi (390 exact) ditolak.
    let mut turun = body_upstream(provider);
    turun["kuota_harian"] = json!(300);
    turun["alasan"] = json!(ALASAN);
    let (s, b) = u
        .kirim(
            Method::PUT,
            &format!("{UPSTREAM}/{upstream}"),
            &c,
            Some(turun),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert_eq!(b["errors"][0]["type"], "allocation_exceeded");

    let audit = u.audit_konfigurasi("downstream_pool", id_a).await;
    assert_eq!(
        audit.iter().map(|a| a.0.as_str()).collect::<Vec<_>>(),
        vec!["buat", "ubah"]
    );
}

/// Request dan baris log sintetis untuk pool `upstream` pada `requested_at`.
async fn baris_log(u: &Uji, pa: Uuid, provider: Uuid, upstream: Uuid, requested_at: DateTime<Utc>) {
    let client = Uuid::now_v7();
    let kredensial = Uuid::now_v7();
    let dpool = Uuid::now_v7();
    let endpoint = Uuid::now_v7();
    let rid = Uuid::now_v7();
    let su = &u.su;
    sqlx::query("INSERT INTO client (client_id, nama) VALUES ($1, $2)")
        .bind(client)
        .bind(nama_unik("klien"))
        .execute(su)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO client_kredensial (credential_id, client_id, jenis, kunci_hash, dibuat_oleh) \
         VALUES ($1, $2, 'api_key', '\\x01', $3)",
    )
    .bind(kredensial)
    .bind(client)
    .bind(pa)
    .execute(su)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO downstream_pool (downstream_pool_id, nama, prioritas) VALUES ($1, $2, 1)",
    )
    .bind(dpool)
    .bind(nama_unik("dp-log"))
    .execute(su)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO downstream_endpoint (downstream_endpoint_id, nama, provider_id, \
         downstream_pool_id, config_versi_aktif) VALUES ($1, $2, $3, $4, 1)",
    )
    .bind(endpoint)
    .bind(nama_unik("ep-log"))
    .bind(provider)
    .bind(dpool)
    .execute(su)
    .await
    .unwrap();
    // Request dan riwayat status pertamanya satu transaksi: trigger T-04
    // ditunda sampai commit.
    let mut tx = su.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO request (request_id, client_id, credential_id, downstream_endpoint_id, \
         downstream_pool_id, provider_id, upstream_pool_id, provider_config_version, \
         endpoint_config_version, mode, prioritas, prioritas_efektif, status, metadata, \
         received_at, attempt_count, dispatch_key, final_kode_transaksi) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, 1, 1, 'sync', 1, 1, 'in_flight', '{}', $8, 1, NULL, NULL)",
    )
    .bind(rid)
    .bind(client)
    .bind(kredensial)
    .bind(endpoint)
    .bind(dpool)
    .bind(provider)
    .bind(upstream)
    .bind(requested_at)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor, terjadi_at) \
         VALUES ($1, 1, NULL, 'in_flight', 'webserver', now())",
    )
    .bind(rid)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    sqlx::query(
        "INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, \
         upstream_pool_id, client_id, downstream_endpoint_id, provider_config_version, \
         endpoint_config_version, requested_at, log_mode, worker_id) \
         VALUES ($1, $2, 1, $3, $4, $5, $6, 1, 1, $7, 'metadata_only', 'worker-uji')",
    )
    .bind(Uuid::now_v7())
    .bind(rid)
    .bind(provider)
    .bind(upstream)
    .bind(client)
    .bind(endpoint)
    .bind(requested_at)
    .execute(su)
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "butuh PostgreSQL; jalankan lewat `make -C backend uji-pg`"]
async fn quota_tracker_membaca_database() {
    let u = siapkan().await;
    let (pa, c) = u.pengguna("platform_admin").await;
    let provider = u.provider(pa).await;
    let upstream = buat_upstream(&u, &c, provider).await;
    let path = format!("/admin/v1/kuota?upstream_pool_id={upstream}");

    let (s, b) = u.kirim(Method::GET, &path, &c, None).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let baris = &b[0];
    assert_eq!(b.as_array().unwrap().len(), 1);
    assert_eq!(baris["kuota_harian"], 1000);
    assert_eq!(baris["kuota_efektif"], 990);
    assert_eq!(baris["terpakai_periode"], 0);
    assert_eq!(baris["sisa_periode"], 990);
    assert_eq!(baris["rate_limit_per_jam"], 3600);
    assert_eq!(baris["porsi_sync_maks"], 720);
    assert_eq!(baris["periode_mulai"], "2026-11-04T17:00:00Z");
    assert_eq!(baris["periode_selesai"], "2026-11-05T17:00:00Z");

    // Satu baris log baru menaikkan terpakai tepat 1 (AC-18).
    baris_log(&u, pa, provider, upstream, t0()).await;
    let (_, b) = u.kirim(Method::GET, &path, &c, None).await;
    assert_eq!(b[0]["terpakai_periode"], 1);
    assert_eq!(b[0]["sisa_periode"], 989);
    assert_eq!(b[0]["terpakai_jam_berjalan"], 1);
    assert_eq!(b[0]["terpakai_sync_jam_berjalan"], 1);

    // Operator boleh membaca; id yang tidak ada 404.
    let (_, c_op) = u.pengguna("operator").await;
    let (s, _) = u.kirim(Method::GET, &path, &c_op, None).await;
    assert_eq!(s, StatusCode::OK);
    let (s, b) = u
        .kirim(
            Method::GET,
            &format!("/admin/v1/kuota?upstream_pool_id={}", Uuid::now_v7()),
            &c,
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert_eq!(b["code"], "not_found");
}

// ---------------------------------------------------------------------------
// ADR-0014 task 15: routes and strategy on the downstream pool
// ---------------------------------------------------------------------------

fn rute_atas(upstream: Uuid, prioritas: i64, bobot: i64, aktif: bool) -> Value {
    json!({ "upstream_pool_id": upstream, "prioritas_rute": prioritas, "bobot": bobot, "aktif": aktif })
}

/// The legacy body (one id plus flat allocation) still works and returns what HEAD returned, plus `strategi_rute` and
/// `rute`.
#[tokio::test]
#[ignore = "butuh PostgreSQL; jalankan lewat `make -C backend uji-pg`"]
async fn downstream_bentuk_lama_mengembalikan_respons_head_ditambah_rute() {
    let u = siapkan().await;
    let (pa, c) = u.pengguna("platform_admin").await;
    let upstream = buat_upstream(&u, &c, u.provider(pa).await).await;

    let mut a = body_downstream(&nama_unik("dp-lama"), upstream);
    a["alokasi_jenis"] = json!("exact");
    a["alokasi_nilai"] = json!(600);
    a["sifat"] = json!("reserved");
    let (s, b) = u.kirim(Method::POST, DOWNSTREAM, &c, Some(a)).await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    // The fields of HEAD, unchanged.
    assert_eq!(b["upstream_pool_ids"], json!([upstream]));
    assert_eq!(b["alokasi_jenis"], "exact");
    assert_eq!(b["alokasi_nilai"], 600.0);
    assert_eq!(b["sifat"], "reserved");
    assert_eq!(b["boleh_pinjam"], false);
    assert_eq!(b["prioritas"], 1);
    assert_eq!(b["aktif"], true);
    // The new ones.
    assert_eq!(b["strategi_rute"], "urutan");
    assert_eq!(
        b["rute"],
        json!([{
            "upstream_pool_id": upstream, "prioritas_rute": 1, "bobot": 1, "aktif": true,
            "alokasi_jenis": "exact", "alokasi_nilai": 600.0, "sifat": "reserved", "boleh_pinjam": false
        }])
    );
}

/// A body with `rute` and no `upstream_pool_ids` passes the required-fields check; three routes round-trip, the flat
/// allocation fields are null (only `boleh_pinjam` is true), a PUT can switch a route off and change the strategy, and
/// the audit rows carry `strategi_rute` and `rute`.
#[tokio::test]
#[ignore = "butuh PostgreSQL; jalankan lewat `make -C backend uji-pg`"]
async fn downstream_tiga_rute_round_trip_sakelar_dan_audit() {
    let u = siapkan().await;
    let (pa, c) = u.pengguna("platform_admin").await;
    let provider = u.provider(pa).await;
    let a = buat_upstream(&u, &c, provider).await;
    let b = buat_upstream(&u, &c, provider).await;
    let d = buat_upstream(&u, &c, provider).await;

    let nama = nama_unik("dp-tiga");
    let (s, baru) = u
        .kirim(
            Method::POST,
            DOWNSTREAM,
            &c,
            Some(json!({
                "nama": nama, "strategi_rute": "berbobot",
                "rute": [rute_atas(a, 2, 5, true), rute_atas(b, 1, 3, true), rute_atas(d, 2, 1, false)]
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{baru}");
    let id: Uuid = baru["downstream_pool_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(baru["strategi_rute"], "berbobot");
    // Ordered by (prioritas_rute, upstream_pool_id): b first, then a and d in id order.
    let mut dua = [a, d];
    dua.sort();
    assert_eq!(
        baru["upstream_pool_ids"],
        json!([b, dua[0], dua[1]]),
        "{baru}"
    );
    let rute = baru["rute"].as_array().unwrap();
    assert_eq!(rute.len(), 3);
    assert_eq!(rute[0]["upstream_pool_id"], b.to_string().as_str());
    assert_eq!(
        (
            rute[0]["prioritas_rute"].as_i64(),
            rute[0]["bobot"].as_i64()
        ),
        (Some(1), Some(3))
    );
    let rute_d = rute
        .iter()
        .find(|r| r["upstream_pool_id"] == d.to_string().as_str())
        .unwrap();
    assert_eq!(rute_d["aktif"], false);
    assert!(
        rute.iter()
            .all(|r| r["alokasi_jenis"].is_null() && r["boleh_pinjam"] == true)
    );
    // Flat fields: null except boleh_pinjam (ADR-0014 D11 butir 3).
    assert!(
        baru["alokasi_jenis"].is_null()
            && baru["alokasi_nilai"].is_null()
            && baru["sifat"].is_null()
    );
    assert_eq!(baru["boleh_pinjam"], true);

    let (s, g) = u
        .kirim(Method::GET, &format!("{DOWNSTREAM}/{id}"), &c, None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(g, baru, "GET equals the create response");

    // PUT: switch a off, change the strategy; a later PUT without `strategi_rute` resets it to `urutan`.
    let (s, ubah) = u
        .kirim(
            Method::PUT,
            &format!("{DOWNSTREAM}/{id}"),
            &c,
            Some(json!({
                "nama": nama, "strategi_rute": "round_robin", "alasan": ALASAN,
                "rute": [rute_atas(a, 2, 5, false), rute_atas(b, 1, 3, true), rute_atas(d, 2, 1, false)]
            })),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{ubah}");
    assert_eq!(ubah["strategi_rute"], "round_robin");
    let rute_a = ubah["rute"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["upstream_pool_id"] == a.to_string().as_str())
        .unwrap();
    assert_eq!(rute_a["aktif"], false);
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM downstream_pool_rute WHERE downstream_pool_id = $1 AND aktif",
    )
    .bind(id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(n, 1);
    let (s, reset) = u
        .kirim(
            Method::PUT,
            &format!("{DOWNSTREAM}/{id}"),
            &c,
            Some(json!({ "nama": nama, "alasan": ALASAN, "rute": [rute_atas(b, 1, 3, true)] })),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{reset}");
    assert_eq!(reset["strategi_rute"], "urutan");
    assert_eq!(reset["rute"].as_array().unwrap().len(), 1);

    // Audit: one row per write, with the strategy and the routes in nilai_baru.
    let audit: Vec<(String, Option<Value>, Option<Value>)> = sqlx::query_as(
        "SELECT aksi, nilai_lama, nilai_baru FROM audit_konfigurasi \
         WHERE entitas_jenis = 'downstream_pool' AND entitas_id = $1 ORDER BY terjadi_at",
    )
    .bind(id)
    .fetch_all(&u.su)
    .await
    .unwrap();
    assert_eq!(
        audit.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(),
        ["buat", "ubah", "ubah"]
    );
    let baru_1 = audit[0].2.as_ref().unwrap();
    assert_eq!(baru_1["strategi_rute"], "berbobot");
    assert_eq!(baru_1["rute"].as_array().unwrap().len(), 3);
    let (lama_2, baru_2) = (audit[1].1.as_ref().unwrap(), audit[1].2.as_ref().unwrap());
    assert_eq!(lama_2["strategi_rute"], "berbobot");
    assert_eq!(baru_2["strategi_rute"], "round_robin");
}

/// The 422 matrix of the route body. Every refusal writes nothing.
#[tokio::test]
#[ignore = "butuh PostgreSQL; jalankan lewat `make -C backend uji-pg`"]
async fn downstream_rute_422_bentuk_jumlah_ganda_rentang_alokasi_dan_provider() {
    let u = siapkan().await;
    let (pa, c) = u.pengguna("platform_admin").await;
    let p1 = u.provider(pa).await;
    let p2 = u.provider(pa).await;
    let a = buat_upstream(&u, &c, p1).await;
    let b = buat_upstream(&u, &c, p1).await;
    let lain = buat_upstream(&u, &c, p2).await;
    let n = nama_unik("dp-matriks");

    let kirim = |extra: Value| {
        let mut body = extra;
        body["nama"] = json!(n);
        u.kirim(Method::POST, DOWNSTREAM, &c, Some(body))
    };

    // Both shapes together.
    let (s, r) =
        kirim(json!({ "upstream_pool_ids": [a], "rute": [rute_atas(a, 1, 1, true)] })).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{r}");
    assert_eq!(
        kode_error(&r),
        [("upstream_pool_ids".to_owned(), "not_allowed".to_owned())]
    );
    // Neither shape.
    let (s, r) = kirim(json!({})).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{r}");
    assert_eq!(kode_error(&r), [("rute".to_owned(), "missing".to_owned())]);
    // Zero and eleven routes.
    let (s, r) = kirim(json!({ "rute": [] })).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{r}");
    assert_eq!(
        kode_error(&r),
        [("rute".to_owned(), "invalid_count".to_owned())]
    );
    let mut sebelas = Vec::new();
    for _ in 0..11 {
        sebelas.push(rute_atas(buat_upstream(&u, &c, p1).await, 1, 1, true));
    }
    let (s, r) = kirim(json!({ "rute": sebelas })).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{r}");
    assert_eq!(
        kode_error(&r),
        [("rute".to_owned(), "invalid_count".to_owned())]
    );
    assert_eq!(r["errors"][0]["ctx"]["limit"], 10.0);
    // Duplicate id, range, none active.
    let (s, r) =
        kirim(json!({ "rute": [rute_atas(a, 1, 1, true), rute_atas(a, 1, 1, true)] })).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{r}");
    assert_eq!(
        kode_error(&r),
        [("rute/1/upstream_pool_id".to_owned(), "repeated".to_owned())]
    );
    let (s, r) = kirim(json!({ "rute": [rute_atas(a, 101, 1001, true)] })).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{r}");
    assert_eq!(
        kode_error(&r),
        [
            (
                "rute/0/prioritas_rute".to_owned(),
                "out_of_range".to_owned()
            ),
            ("rute/0/bobot".to_owned(), "out_of_range".to_owned())
        ]
    );
    let (s, r) =
        kirim(json!({ "rute": [rute_atas(a, 1, 1, false), rute_atas(b, 1, 1, false)] })).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{r}");
    assert_eq!(
        kode_error(&r),
        [("rute".to_owned(), "at_least_one_active".to_owned())]
    );
    // Unknown upstream pool.
    let (s, r) = kirim(json!({ "rute": [rute_atas(Uuid::now_v7(), 1, 1, true)] })).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{r}");
    assert_eq!(
        kode_error(&r),
        [(
            "rute/0/upstream_pool_id".to_owned(),
            "does_not_exist".to_owned()
        )]
    );
    // Allocation on two routes (ADR-0014 D12).
    let mut dua = vec![rute_atas(a, 1, 1, true), rute_atas(b, 2, 1, true)];
    dua[0]["alokasi_jenis"] = json!("exact");
    dua[0]["alokasi_nilai"] = json!(5);
    dua[0]["sifat"] = json!("reserved");
    let (s, r) = kirim(json!({ "rute": dua })).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{r}");
    let kode = kode_error(&r);
    assert_eq!(kode.len(), 3, "{r}");
    assert!(
        kode.iter()
            .all(|(_, t)| t == "multi_route_allocation_unsupported"),
        "{kode:?}"
    );
    // Two providers on two routes.
    let (s, r) =
        kirim(json!({ "rute": [rute_atas(a, 1, 1, true), rute_atas(lain, 2, 1, true)] })).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{r}");
    assert_eq!(
        kode_error(&r),
        [(
            "rute/1/upstream_pool_id".to_owned(),
            "provider_mismatch".to_owned()
        )]
    );
    let ada: i64 = sqlx::query_scalar("SELECT count(*) FROM downstream_pool WHERE nama = $1")
        .bind(&n)
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert_eq!(ada, 0, "no refusal wrote a row");

    // A single route is not checked against anything else (R-1).
    let (s, r) = u
        .kirim(
            Method::POST,
            DOWNSTREAM,
            &c,
            Some(json!({ "nama": nama_unik("dp-satu"), "rute": [rute_atas(lain, 1, 1, true)] })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{r}");
}

/// The provider rule counts the endpoints of the pool too: a single-route pool whose endpoint has another provider than
/// its route can still be edited (R-1), but a second route is refused as `provider_mismatch` on the route list.
#[tokio::test]
#[ignore = "butuh PostgreSQL; jalankan lewat `make -C backend uji-pg`"]
async fn downstream_endpoint_provider_lain_menolak_rute_kedua_bukan_rute_pertama() {
    let u = siapkan().await;
    let (pa, c) = u.pengguna("platform_admin").await;
    let p_ep = u.provider(pa).await;
    let p_up = u.provider(pa).await;
    let a = buat_upstream(&u, &c, p_up).await;
    let b = buat_upstream(&u, &c, p_up).await;

    let nama = nama_unik("dp-ep");
    let (s, dp) = u
        .kirim(
            Method::POST,
            DOWNSTREAM,
            &c,
            Some(body_downstream(&nama, a)),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{dp}");
    let id: Uuid = dp["downstream_pool_id"].as_str().unwrap().parse().unwrap();
    sqlx::query(
        "INSERT INTO downstream_endpoint (downstream_endpoint_id, nama, provider_id, downstream_pool_id) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(Uuid::now_v7())
    .bind(nama_unik("ep"))
    .bind(p_ep)
    .bind(id)
    .execute(&u.su)
    .await
    .unwrap();

    // One route whose provider differs from the endpoint's: still editable.
    let (s, r) = u
        .kirim(
            Method::PUT,
            &format!("{DOWNSTREAM}/{id}"),
            &c,
            Some(json!({ "nama": nama, "alasan": ALASAN, "upstream_pool_ids": [b] })),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{r}");
    // Two routes: refused, and the pool keeps its single route.
    let (s, r) = u
        .kirim(
            Method::PUT,
            &format!("{DOWNSTREAM}/{id}"),
            &c,
            Some(json!({
                "nama": nama, "alasan": ALASAN,
                "rute": [rute_atas(a, 1, 1, true), rute_atas(b, 2, 1, true)]
            })),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{r}");
    let kode = kode_error(&r);
    assert!(!kode.is_empty());
    assert!(
        kode.iter().all(|(_, t)| t == "provider_mismatch"),
        "{kode:?}"
    );
    let (_, g) = u
        .kirim(Method::GET, &format!("{DOWNSTREAM}/{id}"), &c, None)
        .await;
    assert_eq!(g["upstream_pool_ids"], json!([b]));
}

/// A PUT in the old shape (`upstream_pool_ids`) on a pool that has two or more routes would flatten it to one route and reset
/// its strategy. It is refused with 422 `legacy_shape_on_multi_route`; the pool is unchanged, and the old shape still works on
/// a single-route pool.
#[tokio::test]
#[ignore = "butuh PostgreSQL; jalankan lewat `make -C backend uji-pg`"]
async fn downstream_put_bentuk_lama_pada_pool_multi_rute_ditolak_422() {
    let u = siapkan().await;
    let (pa, c) = u.pengguna("platform_admin").await;
    let provider = u.provider(pa).await;
    let a = buat_upstream(&u, &c, provider).await;
    let b = buat_upstream(&u, &c, provider).await;
    let nama = nama_unik("dp-lama-multi");
    let (s, dp) = u
        .kirim(
            Method::POST,
            DOWNSTREAM,
            &c,
            Some(json!({
                "nama": nama, "strategi_rute": "berbobot",
                "rute": [rute_atas(a, 1, 3, true), rute_atas(b, 2, 1, true)]
            })),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{dp}");
    let id: Uuid = dp["downstream_pool_id"].as_str().unwrap().parse().unwrap();

    let (s, r) = u
        .kirim(
            Method::PUT,
            &format!("{DOWNSTREAM}/{id}"),
            &c,
            Some(json!({ "nama": nama, "alasan": ALASAN, "upstream_pool_ids": [a] })),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{r}");
    assert_eq!(
        kode_error(&r),
        [(
            "upstream_pool_ids".to_owned(),
            "legacy_shape_on_multi_route".to_owned()
        )]
    );
    let msg = r["errors"][0]["msg"].as_str().unwrap();
    assert!(
        msg.contains("rute") && msg.contains("strategi_rute"),
        "{msg}"
    );
    let (_, g) = u
        .kirim(Method::GET, &format!("{DOWNSTREAM}/{id}"), &c, None)
        .await;
    assert_eq!(g, dp, "the pool is unchanged");

    // The new shape on the same pool still works, and so does the old shape once the pool has one route.
    let (s, r) = u
        .kirim(
            Method::PUT,
            &format!("{DOWNSTREAM}/{id}"),
            &c,
            Some(json!({ "nama": nama, "alasan": ALASAN, "rute": [rute_atas(a, 1, 1, true)] })),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{r}");
    let (s, r) = u
        .kirim(
            Method::PUT,
            &format!("{DOWNSTREAM}/{id}"),
            &c,
            Some(json!({ "nama": nama, "alasan": ALASAN, "upstream_pool_ids": [b] })),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{r}");
}
