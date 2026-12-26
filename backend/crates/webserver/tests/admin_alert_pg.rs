//! Ambang alert lewat HTTP terhadap PostgreSQL asli (BE-3): `listAlertThresholds` dan
//! `updateAlertThreshold`. Dijalankan oleh `make -C backend uji-pg`; `#[ignore]` karena butuh
//! `POOLROUTER_TEST_DATABASE_URL`.
//!
//! Router yang diuji adalah router admin produksi (`admin::sesi::router`) dengan cookie sesi dan
//! `Origin` asli, terhubung sebagai `pr_admin_api`. Fixture dan pemeriksaan tabel memakai URL
//! superuser. Database dipakai bersama uji lain: setiap uji memulihkan kelima ambang ke bawaan
//! ADR di akhir, dan baris audit dicari lewat `alasan` yang unik per uji.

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
const KEK_HEX: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const KUNCI_HMAC: &[u8] = b"kunci-hmac-sintetis-untuk-uji";
const DAFTAR: &str = "/admin/v1/alert/ambang";

fn env(nama: &str) -> String {
    std::env::var(nama)
        .unwrap_or_else(|_| panic!("{nama} belum diset; jalankan lewat `make -C backend uji-pg`"))
}

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 17, 9, 0, 0).unwrap()
}

fn ubah(nama: &str) -> String {
    format!("{DAFTAR}/{nama}")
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
            "setiap respons no-store"
        );
        (s, b)
    }

    async fn user(&self, uid: Uuid, client_id: Option<Uuid>) {
        sqlx::query(
            "INSERT INTO admin_user (pengguna_id, username, password_hash, client_id) \
             VALUES ($1, $2, 'x', $3)",
        )
        .bind(uid)
        .bind(format!("sintetis-{}", uid.simple()))
        .bind(client_id)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// A client row for a `client_owner`: the role trigger wants `admin_user.client_id` set
    /// before the role row exists.
    async fn klien(&self) -> Uuid {
        let cid = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO client (client_id, nama, limiter_penolakan_burst, \
                    limiter_penolakan_isi_ulang_per_detik) VALUES ($1, $2, 20, 1.0)",
        )
        .bind(cid)
        .bind(format!("sintetis-klien-{}", cid.simple()))
        .execute(&self.pool)
        .await
        .unwrap();
        cid
    }

    /// Pengguna dengan satu peran dan sesi. `mfa` menerbitkan sesi yang sudah lulus langkah MFA.
    async fn pengguna_sesi(&self, peran: &str, mfa: bool) -> (Uuid, String) {
        let uid = Uuid::now_v7();
        let klien = if peran == "client_owner" {
            Some(self.klien().await)
        } else {
            None
        };
        self.user(uid, klien).await;
        let (pengaju, penyetuju) = if matches!(peran, "auditor" | "operator") {
            let a = Uuid::now_v7();
            let b = Uuid::now_v7();
            self.user(a, None).await;
            self.user(b, None).await;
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
        let store = SesiStore::baru(self.pool.clone());
        if mfa {
            store
                .terbitkan_terverifikasi_mfa(uid, &token.hash(), Some("uji"), t0())
                .await
                .unwrap();
        } else {
            store
                .terbitkan(uid, &token.hash(), Some("uji"), t0())
                .await
                .unwrap();
        }
        (uid, format!("{COOKIE_SESI}={}", token.sebagai_b64()))
    }

    async fn pengguna(&self, peran: &str) -> (Uuid, String) {
        self.pengguna_sesi(peran, false).await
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

    async fn nilai(&self, nama: &str) -> Value {
        sqlx::query_scalar("SELECT nilai FROM konfigurasi_platform WHERE kunci = $1")
            .bind(format!("ambang_alert.{nama}"))
            .fetch_one(&self.su)
            .await
            .unwrap()
    }

    /// Baris audit untuk satu `alasan` unik: (pengguna, entitas_id, aksi, nilai_lama, nilai_baru).
    async fn audit(
        &self,
        alasan: &str,
    ) -> Vec<(Uuid, Option<Uuid>, String, Option<Value>, Option<Value>)> {
        sqlx::query_as(
            "SELECT pengguna_id, entitas_id, aksi, nilai_lama, nilai_baru FROM audit_konfigurasi \
             WHERE entitas_jenis = 'konfigurasi_platform' AND alasan = $1",
        )
        .bind(alasan)
        .fetch_all(&self.su)
        .await
        .unwrap()
    }

    /// Kelima ambang kembali ke angka ADR. Urutan menjaga `kuota_peringatan < kuota_kritis`
    /// di setiap langkah, apa pun keadaan awalnya.
    async fn pulihkan(&self) {
        for (nama, nilai) in [
            ("kuota_peringatan", "0.50"),
            ("kuota_kritis", "0.95"),
            ("kuota_peringatan", "0.80"),
            ("dlq_pesan", "0"),
            ("kredensial_sisa_hari", "30"),
            ("admin_mfa_aktif_min", "2"),
        ] {
            sqlx::query("UPDATE konfigurasi_platform SET nilai = $2::jsonb WHERE kunci = $1")
                .bind(format!("ambang_alert.{nama}"))
                .bind(nilai)
                .execute(&self.su)
                .await
                .unwrap();
        }
    }
}

fn alasan_unik(dasar: &str) -> String {
    format!("{dasar} {}", Uuid::now_v7().simple())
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

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat `make -C backend uji-pg`"]
async fn daftar_lima_ambang_untuk_platform_admin_dan_operator() {
    let u = siapkan().await;
    u.pulihkan().await;
    for peran in ["platform_admin", "operator"] {
        let (_, c) = u.pengguna(peran).await;
        let (s, b) = u.kirim(Method::GET, DAFTAR, &c, None).await;
        assert_eq!(s, StatusCode::OK, "{peran}: {b}");
        let daftar = b.as_array().expect("array");
        let nama: Vec<&str> = daftar.iter().map(|a| a["nama"].as_str().unwrap()).collect();
        assert_eq!(
            nama,
            [
                "kuota_peringatan",
                "kuota_kritis",
                "dlq_pesan",
                "kredensial_sisa_hari",
                "admin_mfa_aktif_min"
            ]
        );
        let per_nama = |n: &str| daftar.iter().find(|a| a["nama"] == n).unwrap();
        assert_eq!(per_nama("kuota_peringatan")["nilai"], 0.8);
        assert_eq!(per_nama("kuota_peringatan")["satuan"], "rasio");
        assert_eq!(per_nama("kuota_peringatan")["batas_min"], 0.5);
        assert_eq!(per_nama("kuota_peringatan")["batas_maks"], 0.99);
        assert_eq!(per_nama("kuota_kritis")["nilai"], 0.95);
        assert_eq!(per_nama("kuota_kritis")["batas_min"], 0.51);
        assert_eq!(per_nama("dlq_pesan")["satuan"], "pesan");
        assert_eq!(per_nama("kredensial_sisa_hari")["nilai"], 30.0);
        assert_eq!(per_nama("kredensial_sisa_hari")["satuan"], "hari");
        assert_eq!(per_nama("admin_mfa_aktif_min")["nilai"], 2.0);
        assert_eq!(per_nama("admin_mfa_aktif_min")["batas_maks"], 10.0);
        for a in daftar {
            assert!(a["diubah_at"].is_string(), "{a}");
        }
    }
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat `make -C backend uji-pg`"]
async fn peran_origin_dan_sesi_dijaga() {
    let u = siapkan().await;
    u.pulihkan().await;
    let (_, c_pa) = u.pengguna("platform_admin").await;
    let alasan = alasan_unik("Uji peran dan origin ambang");

    // Tanpa sesi: 401, GET dan PUT.
    let (s, _, b) = u.kirim_dari(Method::GET, DAFTAR, None, ASAL, None).await;
    assert_eq!(
        (s, b["code"].as_str()),
        (StatusCode::UNAUTHORIZED, Some("unauthenticated"))
    );
    let (s, _, b) = u
        .kirim_dari(
            Method::PUT,
            &ubah("dlq_pesan"),
            None,
            ASAL,
            Some(json!({"nilai": 1, "alasan": alasan})),
        )
        .await;
    assert_eq!(
        (s, b["code"].as_str()),
        (StatusCode::UNAUTHORIZED, Some("unauthenticated"))
    );

    // Origin asing pada PUT: 403 origin_tidak_valid, tanpa efek.
    let (s, _, b) = u
        .kirim_dari(
            Method::PUT,
            &ubah("dlq_pesan"),
            Some(&c_pa),
            "https://asing.example.test",
            Some(json!({"nilai": 1, "alasan": alasan})),
        )
        .await;
    assert_eq!(
        (s, b["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("invalid_origin"))
    );
    assert_eq!(u.nilai("dlq_pesan").await, json!(0));
    assert!(u.audit(&alasan).await.is_empty());

    // Auditor dan client_owner tidak boleh membaca maupun mengubah (client_owner disebut khusus di
    // ADR-0006 7.1: menambahkannya ke PERAN harus menggagalkan uji ini); operator boleh membaca tetapi
    // tidak boleh mengubah. Setiap penolakan menulis tepat satu baris audit_akses (AC-4).
    for peran in ["auditor", "client_owner"] {
        let (pengguna, cookie) = u.pengguna(peran).await;
        for (method, path, body) in [
            (Method::GET, DAFTAR.to_owned(), None),
            (
                Method::PUT,
                ubah("dlq_pesan"),
                Some(json!({"nilai": 1, "alasan": alasan})),
            ),
        ] {
            let sebelum = u.jumlah_ditolak(pengguna).await;
            let (s, b) = u.kirim(method.clone(), &path, &cookie, body).await;
            assert_eq!(
                (s, b["code"].as_str()),
                (StatusCode::FORBIDDEN, Some("forbidden")),
                "{peran} {method}"
            );
            assert_eq!(
                u.jumlah_ditolak(pengguna).await,
                sebelum + 1,
                "{peran} {method}"
            );
        }
    }
    let (operator, c_operator) = u.pengguna("operator").await;
    let (s, b) = u.kirim(Method::GET, DAFTAR, &c_operator, None).await;
    assert_eq!(s, StatusCode::OK, "operator membaca daftar: {b}");

    let sebelum_operator = u.jumlah_ditolak(operator).await;
    let (s, b) = u
        .kirim(
            Method::PUT,
            &ubah("dlq_pesan"),
            &c_operator,
            Some(json!({"nilai": 1, "alasan": alasan})),
        )
        .await;
    assert_eq!(
        (s, b["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("forbidden"))
    );
    assert_eq!(u.jumlah_ditolak(operator).await, sebelum_operator + 1);
    // Body rusak dari peran yang salah tetap 403, bukan 400: gerbang lebih dulu dari isi.
    let sebelum_operator = u.jumlah_ditolak(operator).await;
    let (s, _) = u
        .kirim(
            Method::PUT,
            &ubah("dlq_pesan"),
            &c_operator,
            Some(json!({"nilai": "bukan angka"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert_eq!(u.jumlah_ditolak(operator).await, sebelum_operator + 1);
    assert_eq!(u.nilai("dlq_pesan").await, json!(0));
    assert!(u.audit(&alasan).await.is_empty());

    // Platform admin: berhasil.
    let (s, b) = u
        .kirim(
            Method::PUT,
            &ubah("dlq_pesan"),
            &c_pa,
            Some(json!({"nilai": 4, "alasan": alasan})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["nama"], "dlq_pesan");
    assert_eq!(b["nilai"], 4.0);
    u.pulihkan().await;
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat `make -C backend uji-pg`"]
async fn nama_tidak_dikenal_404_tanpa_efek() {
    let u = siapkan().await;
    u.pulihkan().await;
    let (_, c) = u.pengguna("platform_admin").await;
    let alasan = alasan_unik("Uji nama ambang tidak dikenal");
    for nama in [
        "does_not_exist",
        "ambang_alert.dlq_pesan",
        "DLQ_PESAN",
        "kuota_kritis%2F",
    ] {
        let (s, b) = u
            .kirim(
                Method::PUT,
                &ubah(nama),
                &c,
                Some(json!({"nilai": 1, "alasan": alasan})),
            )
            .await;
        assert_eq!(
            (s, b["code"].as_str()),
            (StatusCode::NOT_FOUND, Some("not_found")),
            "{nama}"
        );
    }
    assert!(u.audit(&alasan).await.is_empty());
    let ada: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM konfigurasi_platform WHERE starts_with(kunci, 'ambang_alert.')",
    )
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(ada, 5, "tidak ada kunci baru yang tercipta");
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat `make -C backend uji-pg`"]
async fn nilai_di_luar_rentang_422_per_kunci_tanpa_efek() {
    let u = siapkan().await;
    u.pulihkan().await;
    let (_, c) = u.pengguna("platform_admin").await;
    let alasan = alasan_unik("Uji rentang ambang alert");
    // (nama, nilai ditolak, kode, batas)
    let kasus: [(&str, Value, &str, Option<f64>); 15] = [
        ("kuota_peringatan", json!(0.49), "out_of_range", Some(0.5)),
        ("kuota_peringatan", json!(1.0), "out_of_range", Some(0.99)),
        (
            "kuota_peringatan",
            json!(0.855),
            "string_pattern_mismatch",
            None,
        ),
        ("kuota_kritis", json!(0.50), "out_of_range", Some(0.51)),
        ("kuota_kritis", json!(0.49), "out_of_range", Some(0.51)),
        ("kuota_kritis", json!(1.01), "out_of_range", Some(1.0)),
        ("dlq_pesan", json!(-1), "out_of_range", Some(0.0)),
        ("dlq_pesan", json!(10_001), "out_of_range", Some(10_000.0)),
        ("dlq_pesan", json!(2.5), "string_pattern_mismatch", None),
        ("kredensial_sisa_hari", json!(0), "out_of_range", Some(1.0)),
        (
            "kredensial_sisa_hari",
            json!(366),
            "out_of_range",
            Some(365.0),
        ),
        (
            "kredensial_sisa_hari",
            json!(30.5),
            "string_pattern_mismatch",
            None,
        ),
        ("admin_mfa_aktif_min", json!(0), "out_of_range", Some(1.0)),
        ("admin_mfa_aktif_min", json!(11), "out_of_range", Some(10.0)),
        (
            "admin_mfa_aktif_min",
            json!(1.5),
            "string_pattern_mismatch",
            None,
        ),
    ];
    for (nama, nilai, kode, batas) in kasus {
        let (s, b) = u
            .kirim(
                Method::PUT,
                &ubah(nama),
                &c,
                Some(json!({"nilai": nilai, "alasan": alasan})),
            )
            .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{nama} {nilai}: {b}");
        assert_eq!(b["code"], "validation_error");
        assert_eq!(
            kode_error(&b),
            [("nilai".to_owned(), kode.to_owned())],
            "{nama} {nilai}"
        );
        assert_eq!(
            b["errors"][0]["ctx"]["limit"].as_f64(),
            batas,
            "{nama} {nilai}"
        );
    }
    assert!(u.audit(&alasan).await.is_empty(), "422 tidak menulis audit");
    assert_eq!(u.nilai("kuota_peringatan").await, json!(0.80));
    assert_eq!(u.nilai("dlq_pesan").await, json!(0));

    // Batas yang sah diterima.
    for (nama, nilai) in [
        ("dlq_pesan", json!(10_000)),
        ("kredensial_sisa_hari", json!(365)),
        ("kredensial_sisa_hari", json!(1)),
        ("admin_mfa_aktif_min", json!(10)),
        ("admin_mfa_aktif_min", json!(1)),
        ("kuota_peringatan", json!(0.5)),
        ("kuota_kritis", json!(1.0)),
        ("kuota_kritis", json!(0.51)),
    ] {
        let (s, b) = u
            .kirim(
                Method::PUT,
                &ubah(nama),
                &c,
                Some(json!({"nilai": nilai, "alasan": alasan})),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{nama} {nilai}: {b}");
    }
    u.pulihkan().await;
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat `make -C backend uji-pg`"]
async fn alasan_buruk_422_pada_field_alasan_dan_kedua_field_sekaligus() {
    let u = siapkan().await;
    u.pulihkan().await;
    let (_, c) = u.pengguna("platform_admin").await;
    // Trimmed before measuring: twelve spaces and a short reason padded past ten characters are
    // too short (too short only after the trim), not too long or empty by accident.
    for alasan in ["pendek", &"x".repeat(501), "            ", "    pendek    "] {
        let (s, b) = u
            .kirim(
                Method::PUT,
                &ubah("dlq_pesan"),
                &c,
                Some(json!({"nilai": 3, "alasan": alasan})),
            )
            .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
        assert_eq!(
            kode_error(&b),
            [("alasan".to_owned(), "out_of_range".to_owned())]
        );
    }
    let (s, b) = u
        .kirim(
            Method::PUT,
            &ubah("dlq_pesan"),
            &c,
            Some(json!({"nilai": -5, "alasan": "pendek"})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let mut kode = kode_error(&b);
    kode.sort();
    assert_eq!(
        kode,
        [
            ("alasan".to_owned(), "out_of_range".to_owned()),
            ("nilai".to_owned(), "out_of_range".to_owned())
        ]
    );
    assert_eq!(u.nilai("dlq_pesan").await, json!(0));

    // Spasi di sekeliling alasan yang sah sesudah dipangkas diterima, dan yang tersimpan adalah
    // alasan yang sudah dipangkas.
    let alasan_sah = alasan_unik("Alasan bersih");
    let (s, b) = u
        .kirim(
            Method::PUT,
            &ubah("dlq_pesan"),
            &c,
            Some(json!({"nilai": 3, "alasan": format!("   {alasan_sah}   ")})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(
        u.audit(&alasan_sah).await.len(),
        1,
        "alasan tersimpan terpangkas"
    );
    u.pulihkan().await;

    // Body bukan JSON yang sah atau field asing: 400 dan 422 dari jalur yang sama dengan operasi lain.
    let (s, _) = u
        .kirim(
            Method::PUT,
            &ubah("dlq_pesan"),
            &c,
            Some(json!({"nilai": 3, "alasan": "alasan cukup panjang", "lain": 1})),
        )
        .await;
    assert!(
        matches!(
            s,
            StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY
        ),
        "{s}"
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat `make -C backend uji-pg`"]
async fn ubah_menulis_satu_baris_audit_lama_baru_alasan_dalam_transaksi_yang_sama() {
    let u = siapkan().await;
    u.pulihkan().await;
    let (pa, c) = u.pengguna("platform_admin").await;
    let alasan = alasan_unik("Menaikkan ambang DLQ sementara");

    let (s, b) = u
        .kirim(
            Method::PUT,
            &ubah("dlq_pesan"),
            &c,
            Some(json!({"nilai": 5, "alasan": alasan})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["nilai"], 5.0);
    assert_eq!(b["satuan"], "pesan");
    assert_eq!(b["batas_maks"], 10_000.0);

    assert_eq!(u.nilai("dlq_pesan").await, json!(5));
    let diubah_oleh: Option<Uuid> = sqlx::query_scalar(
        "SELECT diubah_oleh FROM konfigurasi_platform WHERE kunci = 'ambang_alert.dlq_pesan'",
    )
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(diubah_oleh, Some(pa));

    let baris = u.audit(&alasan).await;
    assert_eq!(baris.len(), 1, "tepat satu baris audit");
    let (pelaku, entitas_id, aksi, lama, baru) = &baris[0];
    assert_eq!(*pelaku, pa);
    assert_eq!(*entitas_id, None);
    assert_eq!(aksi, "ubah");
    assert_eq!(
        lama.as_ref().unwrap(),
        &json!({"nama": "dlq_pesan", "nilai": 0})
    );
    assert_eq!(
        baru.as_ref().unwrap(),
        &json!({"nama": "dlq_pesan", "nilai": 5})
    );

    // Daftar membaca nilai baru dan `diubah_at` baru.
    let (_, daftar) = u.kirim(Method::GET, DAFTAR, &c, None).await;
    let dlq = daftar
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["nama"] == "dlq_pesan")
        .unwrap();
    assert_eq!(dlq["nilai"], 5.0);
    u.pulihkan().await;
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat `make -C backend uji-pg`"]
async fn rasio_dua_desimal_disimpan_apa_adanya_dan_urutan_peringatan_di_bawah_kritis_dijaga() {
    let u = siapkan().await;
    u.pulihkan().await;
    let (_, c) = u.pengguna("platform_admin").await;
    let alasan = alasan_unik("Uji rasio dan urutan kuota");

    let (s, b) = u
        .kirim(
            Method::PUT,
            &ubah("kuota_peringatan"),
            &c,
            Some(json!({"nilai": 0.85, "alasan": alasan})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["nilai"], 0.85);
    let teks: String = sqlx::query_scalar(
        "SELECT nilai::text FROM konfigurasi_platform WHERE kunci = 'ambang_alert.kuota_peringatan'",
    )
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(teks, "0.85", "yang diketik admin adalah yang tersimpan");

    // Peringatan harus di bawah kritis (0.95), dan sebaliknya.
    for (nama, nilai) in [
        ("kuota_peringatan", 0.95),
        ("kuota_peringatan", 0.97),
        ("kuota_kritis", 0.85),
        ("kuota_kritis", 0.7),
    ] {
        let (s, b) = u
            .kirim(
                Method::PUT,
                &ubah(nama),
                &c,
                Some(json!({"nilai": nilai, "alasan": alasan})),
            )
            .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{nama} {nilai}: {b}");
        assert_eq!(
            kode_error(&b),
            [("nilai".to_owned(), "invalid_order".to_owned())],
            "{nama} {nilai}"
        );
    }
    assert_eq!(u.nilai("kuota_peringatan").await, json!(0.85));
    assert_eq!(u.nilai("kuota_kritis").await, json!(0.95));

    // Pasangan yang sah: kritis naik dulu, lalu peringatan menyusul.
    let (s, _) = u
        .kirim(
            Method::PUT,
            &ubah("kuota_kritis"),
            &c,
            Some(json!({"nilai": 0.99, "alasan": alasan})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = u
        .kirim(
            Method::PUT,
            &ubah("kuota_peringatan"),
            &c,
            Some(json!({"nilai": 0.97, "alasan": alasan})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        u.audit(&alasan).await.len(),
        3,
        "satu baris per perubahan yang berhasil"
    );
    u.pulihkan().await;
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat `make -C backend uji-pg`"]
async fn audit_gagal_membatalkan_perubahan_nilai() {
    let u = siapkan().await;
    u.pulihkan().await;
    let (_, c) = u.pengguna("platform_admin").await;
    let token = Uuid::now_v7().simple().to_string();
    let alasan = format!("Uji audit gagal {token}");

    // Trigger uji: audit untuk alasan ini ditolak, jadi INSERT audit di transaksi yang sama gagal.
    let fungsi = format!("tg_uji_audit_gagal_{token}");
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "CREATE FUNCTION {fungsi}() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN RAISE EXCEPTION 'audit sengaja gagal (uji)'; END $$; \
         CREATE TRIGGER {fungsi} BEFORE INSERT ON audit_konfigurasi FOR EACH ROW \
           WHEN (NEW.alasan = '{alasan}') EXECUTE FUNCTION {fungsi}();"
    )))
    .execute(&u.su)
    .await
    .unwrap();

    let (s, h, b) = u
        .kirim_dari(
            Method::PUT,
            &ubah("dlq_pesan"),
            Some(&c),
            ASAL,
            Some(json!({"nilai": 7, "alasan": alasan})),
        )
        .await;
    let sesudah = u.nilai("dlq_pesan").await;
    let baris = u.audit(&alasan).await;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "DROP TRIGGER {fungsi} ON audit_konfigurasi; DROP FUNCTION {fungsi}();"
    )))
    .execute(&u.su)
    .await
    .unwrap();

    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "{b}");
    assert_eq!(b["code"], "service_unavailable");
    // The spec lists `Problem503Admin` for this operation, and that response carries `Retry-After`.
    assert_eq!(
        h.get(header::RETRY_AFTER).map(|v| v.to_str().unwrap()),
        Some("5")
    );
    assert_eq!(
        sesudah,
        json!(0),
        "audit gagal: nilai kembali ke yang lama (satu transaksi)"
    );
    assert!(baris.is_empty());
    u.pulihkan().await;
}
