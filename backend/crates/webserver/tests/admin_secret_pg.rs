//! `listSecrets`, `putSecret`, `deleteSecret` over HTTP against a real
//! PostgreSQL (ARC-48; AC-1..AC-11). Run by `make -C backend uji-pg`;
//! `#[ignore]`d because it needs `POOLROUTER_TEST_DATABASE_URL`.
//!
//! Reads of the secret row itself go through `POOLROUTER_TEST_DATABASE_URL_SU`:
//! `pr_admin_api` cannot select the envelope columns, which is the point of AC-8,
//! so the test proves the stored bytes open with the KEK and contain no
//! plaintext from the outside, as superuser. Every value here is synthetic.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::{DateTime, TimeZone, Utc};
use poolrouter_core::admin::sesi_store::SesiStore;
use poolrouter_core::admin::{AsalUi, TokenSesi};
use poolrouter_core::secret::{Amplop, Brankas, aad_upstream_pool};
use poolrouter_webserver::admin::pembatas::PembatasLogin;
use poolrouter_webserver::admin::sesi::{AdminState, COOKIE_SESI, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const ASAL: &str = "https://ui.example.test";

/// Synthetic KEK, 64 hex characters: the form `Brankas::dari_isi_kek` accepts
/// from the secret file. Never a real key.
const KEK_HEX: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

const KUNCI_HMAC: &[u8] = b"kunci-hmac-sintetis-untuk-uji";

const SECRETS: &str = "/admin/v1/secrets";

fn redis_ujian() -> String {
    std::env::var("POOLROUTER_TEST_REDIS")
        .expect("POOLROUTER_TEST_REDIS belum diset; jalankan lewat `make -C backend uji-pg`")
}

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 5, 9, 0, 0).unwrap()
}

/// One app instance plus both connections: `pr_admin_api` (what handlers get)
/// and the superuser (only for reading audit rows and the envelope columns).
struct Uji {
    app: Router,
    pool: PgPool,
    su: PgPool,
}

type BarisAmplop = (Vec<u8>, Vec<u8>, Vec<u8>, String);

impl Uji {
    async fn kirim(
        &self,
        method: Method,
        path: &str,
        cookie: Option<&str>,
        origin: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, HeaderMap, Value) {
        let mut req = Request::builder().method(method).uri(path);
        if let Some(c) = cookie {
            req = req.header(header::COOKIE, c);
        }
        if let Some(o) = origin {
            req = req.header(header::ORIGIN, o);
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

    /// A user with the given roles and one live session; returns the cookie.
    /// `auditor`/`operator` need the separation-of-duties triple the schema
    /// enforces (`peran_pemisahan_tugas`: proposer, approver and holder are three
    /// different people), so those roles get two extra synthetic users.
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
                "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, disetujui_oleh)                  VALUES ($1, $2, coalesce($3, $1), $4)",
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
            .terbitkan_terverifikasi_mfa(uid, &token.hash(), Some("uji"), t0())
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

    /// An active provider whose current configuration mentions `{{secret.<nama>}}`.
    async fn provider_pemakai(&self, nama: &str, pembuat: Uuid) -> Uuid {
        let pid = Uuid::now_v7();
        sqlx::query("INSERT INTO provider (provider_id, nama) VALUES ($1, $2)")
            .bind(pid)
            .bind(format!("prov-{}", pid.simple()))
            .execute(&self.pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO provider_config_versi \
             (provider_id, versi, config_schema_version, log_mode, dokumen, dibuat_oleh) \
             VALUES ($1, 1, 1, 'metadata_only', $2::jsonb, $3)",
        )
        .bind(pid)
        .bind(format!(
            r#"{{"template_body": "{{{{\"NIK\":\"{{{{secret.{nama}}}}}\"}}}}"}}"#
        ))
        .bind(pembuat)
        .execute(&self.pool)
        .await
        .unwrap();
        pid
    }

    /// The stored envelope, rebuilt into the type the cipher module verifies.
    async fn amplop(&self, nama: &str) -> Option<Amplop> {
        let baris: Option<BarisAmplop> = sqlx::query_as(
            "SELECT secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id \
             FROM provider_secret WHERE nama_secret = $1",
        )
        .bind(nama)
        .fetch_optional(&self.su)
        .await
        .unwrap();
        baris.map(|(ciphertext, dek_terbungkus, nonce, kek_id)| Amplop {
            nama: nama.to_owned(),
            ciphertext,
            dek_terbungkus,
            nonce: nonce.as_slice().try_into().expect("nonce 12 byte"),
            kek_id,
        })
    }

    async fn versi(&self, nama: &str) -> Option<i32> {
        sqlx::query_scalar("SELECT secret_versi FROM provider_secret WHERE nama_secret = $1")
            .bind(nama)
            .fetch_optional(&self.su)
            .await
            .unwrap()
    }

    async fn audit_konfigurasi(&self, nama: &str) -> Vec<(String, String, Value, Value, String)> {
        // `nilai_baru`/`nilai_lama` describe the change; they carry the version,
        // never the value.
        sqlx::query_as(
            "SELECT aksi, entitas_jenis, nilai_lama, nilai_baru, alasan FROM audit_konfigurasi \
             WHERE entitas_jenis = 'provider_secret' AND (nilai_baru->>'nama' = $1 \
               OR nilai_lama->>'nama' = $1) ORDER BY terjadi_at",
        )
        .bind(nama)
        .fetch_all(&self.su)
        .await
        .unwrap()
    }
}

async fn siapkan() -> Uji {
    siapkan_dengan_redis(redis_ujian()).await
}

/// `redis_admin` adalah Redis yang dilihat state admin (kesehatan akun); limiter login tetap Redis uji.
async fn siapkan_dengan_redis(redis_admin: String) -> Uji {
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
        redis::Client::open(redis_admin).unwrap(),
    )
    .dengan_jam(Arc::new(t0));
    let app = router(state).layer(MockConnectInfo(SocketAddr::from(([203, 0, 113, 9], 4000))));
    Uji { app, pool, su }
}

/// A name unique to this run, shaped like the contract regex.
fn nama_unik(dasar: &str) -> String {
    format!("{dasar}_{}", &Uuid::now_v7().simple().to_string()[..8])
}

fn jalur(nama: &str) -> String {
    format!("{SECRETS}/{nama}")
}

fn isi(nilai: &str) -> Value {
    serde_json::json!({ "nilai": nilai })
}

fn no_store(h: &HeaderMap) {
    assert_eq!(h[header::CACHE_CONTROL], "no-store");
}

#[tokio::test]
#[ignore]
async fn put_list_delete_putaran_penuh() {
    let u = siapkan().await;
    let (_, pa) = u.pengguna(&["platform_admin"]).await;
    let nama = nama_unik("SINTETIS_PW");
    let nilai = "rahasia-sintetis-pertama";

    // AC-1: the operation is mounted and answers 204, not 501.
    let (st, h, _) = u
        .kirim(
            Method::PUT,
            &jalur(&nama),
            Some(&pa),
            Some(ASAL),
            Some(isi(nilai)),
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    no_store(&h);

    // AC-8/AC-11: the row holds an envelope that opens with the KEK, has a fresh
    // nonce, and matches the KEK id of this deployment.
    let brankas = Brankas::dari_isi_kek(KEK_HEX).unwrap();
    let amplop = u.amplop(&nama).await.expect("baris tersimpan");
    assert_eq!(amplop.kek_id, brankas.kek_id(), "kek_id tercatat (AC-8)");
    assert_eq!(amplop.dek_terbungkus.len(), 12 + 32 + 16);
    assert_eq!(
        brankas.dekripsi(&amplop).unwrap().expose(),
        nilai,
        "amplop terbuka dengan KEK"
    );
    assert!(
        !amplop
            .ciphertext
            .windows(nilai.len())
            .any(|w| w == nilai.as_bytes()),
        "ciphertext tidak memuat plaintext"
    );
    assert_eq!(u.versi(&nama).await, Some(1));

    // AC-9: list answers name, masking and usage count, never the value.
    let (st, h, j) = u.kirim(Method::GET, SECRETS, Some(&pa), None, None).await;
    assert_eq!(st, StatusCode::OK);
    no_store(&h);
    let baris = j
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["nama"] == nama.as_str())
        .expect("secret ada di daftar")
        .clone();
    assert_eq!(baris["tersamar"], true);
    assert_eq!(baris["dipakai_oleh_provider_count"], 0);
    assert!(
        j.to_string().find(nilai).is_none(),
        "nilai tidak pernah dikirim"
    );

    // AC-11: a second write bumps the version and re-seals with a new nonce.
    let (st, _, _) = u
        .kirim(
            Method::PUT,
            &jalur(&nama),
            Some(&pa),
            Some(ASAL),
            Some(isi("rahasia-sintetis-kedua")),
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let baru = u.amplop(&nama).await.expect("baris tersimpan");
    assert_eq!(u.versi(&nama).await, Some(2));
    assert_ne!(baru.nonce, amplop.nonce, "nonce baru");
    assert_ne!(baru.ciphertext, amplop.ciphertext);
    assert_eq!(baru.dek_terbungkus.len(), 60);

    // AC-10: a secret nobody uses can be deleted.
    let (st, h, _) = u
        .kirim(Method::DELETE, &jalur(&nama), Some(&pa), Some(ASAL), None)
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    no_store(&h);
    assert_eq!(u.versi(&nama).await, None);
}

#[tokio::test]
#[ignore]
async fn put_nama_tidak_sah_422_tanpa_menyimpan() {
    let u = siapkan().await;
    let (_, pa) = u.pengguna(&["platform_admin"]).await;

    for (nama, kode) in [
        ("1MULAI_ANGKA", "string_pattern_mismatch"),
        ("ADA-SPASI", "string_pattern_mismatch"),
        ("ADA.SPASI", "string_pattern_mismatch"),
        ("", "string_pattern_mismatch"),
        (
            Box::leak("A".repeat(65).into_boxed_str()) as &str,
            "out_of_range",
        ),
    ] {
        let (st, h, j) = u
            .kirim(
                Method::PUT,
                &jalur(nama),
                Some(&pa),
                Some(ASAL),
                Some(isi("sintetis")),
            )
            .await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "nama {nama:?}");
        no_store(&h);
        assert_eq!(j["code"], "validation_error");
        assert_eq!(j["errors"][0]["loc"], json!(["nama"]));
        assert_eq!(j["errors"][0]["type"], kode, "nama {nama:?}");
        assert!(
            j["errors"][0].get("posisi").is_none(),
            "422 secret bukan galat template"
        );
        assert!(
            j.to_string().find("sintetis").is_none(),
            "nilai tidak dipantulkan"
        );
    }

    // AC-7: a body that is not `{"nilai": ...}` is a validation failure too.
    // The central mapping names the real failing field: a missing `nilai` is `wajib`, an extra
    // key is `tidak_dikenal`; neither echoes a value.
    for (badan, field, kode) in [
        (serde_json::json!({}), "nilai", "missing"),
        (
            serde_json::json!({ "nilai": "x", "lain": 1 }),
            "lain",
            "extra_forbidden",
        ),
    ] {
        let (st, _, j) = u
            .kirim(
                Method::PUT,
                &jalur(&nama_unik("BENTUK")),
                Some(&pa),
                Some(ASAL),
                Some(badan),
            )
            .await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(j["code"], "validation_error");
        assert_eq!(loc_jalur(&j["errors"][0]), field);
        assert_eq!(j["errors"][0]["type"], kode);
    }

    let jumlah: i64 = sqlx::query_scalar("SELECT count(*) FROM provider_secret")
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert_eq!(
        jumlah, 0,
        "tidak ada baris yang tersimpan dari badan tidak sah"
    );
}

#[tokio::test]
#[ignore]
async fn tanpa_sesi_401_di_tiga_operasi() {
    let u = siapkan().await;
    let nama = nama_unik("TANPA_SESI");
    for (method, path, badan) in [
        (Method::GET, SECRETS.to_owned(), None),
        (Method::PUT, jalur(&nama), Some(isi("sintetis"))),
        (Method::DELETE, jalur(&nama), None),
    ] {
        let (st, h, j) = u
            .kirim(method.clone(), &path, None, Some(ASAL), badan)
            .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{method} {path}");
        no_store(&h);
        assert_eq!(j["code"], "unauthenticated");
    }
}

#[tokio::test]
#[ignore]
async fn peran_salah_403_dan_tepat_satu_baris_audit() {
    let u = siapkan().await;
    let (uid, auditor) = u.pengguna(&["auditor"]).await;
    let nama = nama_unik("PERAN_SALAH");

    for (method, path, badan) in [
        (Method::GET, SECRETS.to_owned(), None),
        (Method::PUT, jalur(&nama), Some(isi("sintetis"))),
        (Method::DELETE, jalur(&nama), None),
    ] {
        let (st, h, j) = u
            .kirim(method.clone(), &path, Some(&auditor), Some(ASAL), badan)
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{method} {path}");
        no_store(&h);
        assert_eq!(j["code"], "forbidden");
    }

    // AC-4: one row per refused request, with the caller, the role and the origin.
    let baris: Vec<(String, String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT peran, aksi, hasil, sumber_ip, sesi_id FROM audit_akses \
         WHERE pengguna_id = $1 ORDER BY terjadi_at",
    )
    .bind(uid)
    .fetch_all(&u.su)
    .await
    .unwrap();
    assert_eq!(baris.len(), 3, "tiga penolakan, tiga baris (AC-4)");
    for (peran, aksi, hasil, ip, sesi) in baris {
        assert_eq!(peran, "auditor");
        assert_eq!(aksi, "akses_ditolak");
        assert_eq!(hasil, "ditolak");
        assert_eq!(ip, "203.0.113.9");
        assert!(sesi.is_some(), "sesi penolakan tercatat");
    }

    // Nothing was written and no configuration audit row appeared.
    assert_eq!(u.versi(&nama).await, None);
    assert!(u.audit_konfigurasi(&nama).await.is_empty());
}

#[tokio::test]
#[ignore]
async fn origin_asing_403_pada_tulis_tanpa_baris_audit() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let nama = nama_unik("ORIGIN");

    for origin in [Some("https://jahat.example"), Some("null"), None] {
        let (st, _, j) = u
            .kirim(
                Method::PUT,
                &jalur(&nama),
                Some(&pa),
                origin,
                Some(isi("sintetis")),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "origin {origin:?}");
        assert_eq!(j["code"], "invalid_origin");
    }
    // AC-3: the origin check comes first, so the session row and the trail stay untouched.
    let baris: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_akses WHERE pengguna_id = $1")
        .bind(uid)
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert_eq!(baris, 0, "origin asing tidak menulis baris audit");
    assert_eq!(u.versi(&nama).await, None);

    // A GET has no origin requirement, so the same caller can list.
    let (st, _, _) = u
        .kirim(
            Method::GET,
            SECRETS,
            Some(&pa),
            Some("https://jahat.example"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
}

#[tokio::test]
#[ignore]
async fn delete_dipakai_409_lalu_204_setelah_provider_nonaktif() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let nama = nama_unik("DIPAKAI");
    let (st, _, _) = u
        .kirim(
            Method::PUT,
            &jalur(&nama),
            Some(&pa),
            Some(ASAL),
            Some(isi("sintetis")),
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let pid = u.provider_pemakai(&nama, uid).await;

    // AC-9: the usage count sees the provider.
    let (_, _, j) = u.kirim(Method::GET, SECRETS, Some(&pa), None, None).await;
    let baris = j
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["nama"] == nama.as_str())
        .expect("secret ada")
        .clone();
    assert_eq!(baris["dipakai_oleh_provider_count"], 1);

    // AC-10: still in use, so 409 with the provider name in `detail`.
    let (st, h, j) = u
        .kirim(Method::DELETE, &jalur(&nama), Some(&pa), Some(ASAL), None)
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    no_store(&h);
    assert_eq!(j["code"], "secret_in_use");
    let detail = j["detail"].as_str().expect("detail ada");
    assert!(
        detail.contains("prov-"),
        "detail menyebut provider: {detail}"
    );
    assert!(!detail.contains("sintetis"), "detail tanpa nilai secret");
    assert_eq!(u.versi(&nama).await, Some(1), "baris tidak terhapus");

    // Once the provider is inactive, the same delete goes through. Status flips
    // go through the audited function: `pr_admin_api` has no column grant for it.
    sqlx::query("SELECT fn_nonaktifkan_entitas('provider', $1, $2, $3)")
        .bind(pid)
        .bind(uid)
        .bind("uji ARC-48: provider sintetis dinonaktifkan")
        .execute(&u.pool)
        .await
        .unwrap();
    let (st, _, _) = u
        .kirim(Method::DELETE, &jalur(&nama), Some(&pa), Some(ASAL), None)
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    assert_eq!(u.versi(&nama).await, None);
}

#[tokio::test]
#[ignore]
async fn delete_tidak_ada_404() {
    let u = siapkan().await;
    let (_, pa) = u.pengguna(&["platform_admin"]).await;
    let (st, h, j) = u
        .kirim(
            Method::DELETE,
            &jalur(&nama_unik("TIDAK_ADA")),
            Some(&pa),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    no_store(&h);
    assert_eq!(j["code"], "not_found");
}

#[tokio::test]
#[ignore]
async fn audit_konfigurasi_mencatat_pelaku_dan_versi() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let nama = nama_unik("AUDIT");

    for nilai in ["pertama", "kedua"] {
        let (st, _, _) = u
            .kirim(
                Method::PUT,
                &jalur(&nama),
                Some(&pa),
                Some(ASAL),
                Some(isi(nilai)),
            )
            .await;
        assert_eq!(st, StatusCode::NO_CONTENT);
    }
    let (_, _, _) = u
        .kirim(Method::DELETE, &jalur(&nama), Some(&pa), Some(ASAL), None)
        .await;

    // AC-5: who, when, entity, action and the version before/after.
    let baris: Vec<(Uuid, String, String, Option<Value>, Value, String)> = sqlx::query_as(
        "SELECT pengguna_id, aksi, entitas_jenis, nilai_lama, nilai_baru, alasan \
         FROM audit_konfigurasi WHERE entitas_jenis = 'provider_secret' \
           AND (nilai_baru->>'nama' = $1 OR nilai_lama->>'nama' = $1) ORDER BY terjadi_at",
    )
    .bind(&nama)
    .fetch_all(&u.su)
    .await
    .unwrap();
    assert_eq!(baris.len(), 3, "put, put, delete");
    assert!(baris.iter().all(|(pelaku, ..)| *pelaku == uid));
    assert_eq!(baris[0].1, "buat");
    assert_eq!(baris[1].1, "ubah");
    assert_eq!(baris[2].1, "cabut");
    assert!(
        baris
            .iter()
            .all(|(_, _, entitas, ..)| entitas == "provider_secret")
    );
    assert_eq!(baris[0].4["nama"], nama.as_str(), "nama di nilai_baru");
    assert_eq!(baris[0].4["secret_versi"], 1);
    assert_eq!(
        baris[1].3.as_ref().expect("nilai_lama")["secret_versi"],
        1,
        "versi lama pada ubah"
    );
    assert_eq!(baris[1].4["secret_versi"], 2, "versi baru pada ubah");
    assert_eq!(
        baris[2].3.as_ref().expect("nilai_lama")["secret_versi"],
        2,
        "versi yang dicabut"
    );
    assert!(
        baris
            .iter()
            .all(|(_, _, _, _, _, alasan)| alasan.contains(&nama)),
        "alasan menyebut operasi dan nama"
    );
    assert!(
        !serde_json::to_string(&baris).unwrap().contains("pertama"),
        "audit tidak memuat nilai secret"
    );
}

/// AC-6: the value never reaches the logs — not through the handler, not through
/// `Debug` of the envelope, not through an error path.
#[tokio::test]
#[ignore]
async fn nilai_secret_tidak_muncul_di_log() {
    use std::io::Write as _;
    use tracing_subscriber::fmt::MakeWriter;

    #[derive(Clone, Default)]
    struct Penyangga(Arc<Mutex<Vec<u8>>>);

    struct Penulis(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Penulis {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for Penyangga {
        type Writer = Penulis;
        fn make_writer(&'a self) -> Self::Writer {
            let _ = self.0.lock().map(|mut b| b.clear());
            Penulis(Arc::clone(&self.0))
        }
    }

    let penyangga = Penyangga::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(penyangga.clone())
        .finish();
    let _penjaga = tracing::subscriber::set_default(subscriber);

    let u = siapkan().await;
    let (_, pa) = u.pengguna(&["platform_admin"]).await;
    let (_, auditor) = u.pengguna(&["auditor"]).await;
    let nama = nama_unik("LOG");
    let nilai = "sangat-rahasia-sintetis-9f2c";

    let (st, _, _) = u
        .kirim(
            Method::PUT,
            &jalur(&nama),
            Some(&pa),
            Some(ASAL),
            Some(isi(nilai)),
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    // A refusal logs a line, which also proves the capture works.
    let (st, _, _) = u
        .kirim(
            Method::PUT,
            &jalur(&nama),
            Some(&auditor),
            Some(ASAL),
            Some(isi(nilai)),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let ciphertext = u.amplop(&nama).await.expect("baris").ciphertext;
    let heks = ciphertext
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let log = String::from_utf8(penyangga.0.lock().unwrap().clone()).unwrap();
    assert!(!log.is_empty(), "penangkap log bekerja");
    assert!(!log.contains(nilai), "nilai tidak muncul di log");
    assert!(!log.contains(&heks), "ciphertext tidak muncul di log");

    // Clean up the row and the log buffer assertion state for the next test.
    let _ = u
        .kirim(Method::DELETE, &jalur(&nama), Some(&pa), Some(ASAL), None)
        .await;
    let mut b = penyangga.0.lock().unwrap();
    b.clear();
    let _ = b.flush();
}

// ------------------------------------------------------------------ ADR-0014 D2: secret per upstream pool (task 7)

const UPSTREAM_POOLS: &str = "/admin/v1/upstream-pools";

fn jalur_akun(pool: Uuid, nama: &str) -> String {
    format!("{UPSTREAM_POOLS}/{pool}/secrets/{nama}")
}

fn kode_galat(j: &Value) -> Option<String> {
    j["code"].as_str().map(str::to_owned)
}

fn kode_validasi(j: &Value) -> Vec<(String, String)> {
    j["errors"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|e| {
                    (
                        loc_jalur(e),
                        e["type"].as_str().unwrap_or_default().to_owned(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

impl Uji {
    /// Provider aktif yang templatenya merujuk `nama` di URL (kunci di query) dan di body, plus satu upstream pool.
    async fn akun(&self, pembuat: Uuid, nama_secret: &str) -> (Uuid, Uuid) {
        let provider = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO provider (provider_id, nama, config_versi_aktif) VALUES ($1, $2, 1)",
        )
        .bind(provider)
        .bind(format!("prov-{}", provider.simple()))
        .execute(&self.su)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO provider_config_versi (provider_id, versi, config_schema_version, log_mode, dokumen, dibuat_oleh) \
             VALUES ($1, 1, 1, 'metadata_only', $2, $3)",
        )
        .bind(provider)
        .bind(json!({
            "metode": "POST",
            "base_url": format!("https://maps.example.test/api?key={{{{secret.{nama_secret}}}}}"),
            "body_template": "{\"u\":\"{{secret.LAIN_SINTETIS}}\"}",
            "parameters": [], "respons_skema": {}, "tls_trust": "system", "log_mode": "metadata_only"
        }))
        .bind(pembuat)
        .execute(&self.su)
        .await
        .unwrap();
        let pool = self.upstream_pool(provider).await;
        (provider, pool)
    }

    async fn upstream_pool(&self, provider: Uuid) -> Uuid {
        let pool = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian, margin_kuota) \
             VALUES ($1, $2, $3, 100, 0.01)",
        )
        .bind(pool)
        .bind(provider)
        .bind(format!("akun-{}", pool.simple()))
        .execute(&self.su)
        .await
        .unwrap();
        pool
    }

    /// Pengguna dengan TOTP aktif dan sesi tanpa stempel MFA segar (perangkat lain).
    async fn pengguna_totp_basi(&self, peran: &str) -> String {
        let uid = Uuid::now_v7();
        self.user(uid).await;
        sqlx::query(
            "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh) VALUES ($1, $2, $1)",
        )
        .bind(uid)
        .bind(peran)
        .execute(&self.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO pengguna_mfa (pengguna_id, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, status, dikonfirmasi_at) \
             VALUES ($1, '\\xaa', '\\xbb', '\\xcc', 'kek-uji', 'aktif', now())",
        )
        .bind(uid)
        .execute(&self.su)
        .await
        .unwrap();
        let token = TokenSesi::baru();
        SesiStore::baru(self.pool.clone())
            .terbitkan(uid, &token.hash(), Some("uji"), t0())
            .await
            .unwrap();
        format!("{COOKIE_SESI}={}", token.sebagai_b64())
    }

    async fn amplop_override(&self, pool: Uuid, nama: &str) -> Option<Amplop> {
        let baris: Option<BarisAmplop> = sqlx::query_as(
            "SELECT secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id \
             FROM upstream_pool_secret WHERE upstream_pool_id = $1 AND nama_secret = $2",
        )
        .bind(pool)
        .bind(nama)
        .fetch_optional(&self.su)
        .await
        .unwrap();
        baris.map(|(ciphertext, dek_terbungkus, nonce, kek_id)| Amplop {
            // Nama pada amplop adalah AAD yang dipakai buka; sengaja belum diisi.
            nama: String::new(),
            ciphertext,
            dek_terbungkus,
            nonce: nonce.as_slice().try_into().expect("nonce 12 byte"),
            kek_id,
        })
    }

    /// Hapus secret global dan override-nya: `put_nama_tidak_sah_422_tanpa_menyimpan` menganggap
    /// `provider_secret` kosong, jadi setiap uji yang membuat secret harus membersihkannya.
    async fn bersihkan(&self, nama: &str) {
        for sql in [
            "DELETE FROM upstream_pool_secret WHERE nama_secret = $1",
            "DELETE FROM provider_secret WHERE nama_secret = $1",
        ] {
            sqlx::query(sql).bind(nama).execute(&self.su).await.unwrap();
        }
    }

    async fn audit_override(&self, pool: Uuid) -> Vec<(String, Value, Value, String)> {
        sqlx::query_as(
            "SELECT aksi, coalesce(nilai_lama, 'null'::jsonb), coalesce(nilai_baru, 'null'::jsonb), alasan \
               FROM audit_konfigurasi WHERE entitas_jenis = 'upstream_pool_secret' AND entitas_id = $1 \
              ORDER BY terjadi_at",
        )
        .bind(pool)
        .fetch_all(&self.su)
        .await
        .unwrap()
    }
}

async fn redis_koneksi() -> redis::aio::MultiplexedConnection {
    redis::Client::open(redis_ujian())
        .unwrap()
        .get_multiplexed_async_connection()
        .await
        .unwrap()
}

fn kunci_sehat(pool: Uuid) -> String {
    format!("pr:sehat:{{{pool}}}")
}

/// Round trip put, list, put again, delete: sealed with the account AAD, names and versions only on
/// the wire and in the audit trail, and the application log never sees the value.
#[tokio::test]
#[ignore]
async fn override_akun_putaran_penuh_amplop_terikat_aad_dan_tanpa_nilai() {
    use tracing_subscriber::fmt::MakeWriter;
    #[derive(Clone, Default)]
    struct Penyangga(Arc<Mutex<Vec<u8>>>);
    struct Penulis(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Penulis {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl<'a> MakeWriter<'a> for Penyangga {
        type Writer = Penulis;
        fn make_writer(&'a self) -> Self::Writer {
            Penulis(Arc::clone(&self.0))
        }
    }
    let penyangga = Penyangga::default();
    let _jaga = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(penyangga.clone())
            .finish(),
    );

    let u = siapkan().await;
    let (pa, c) = u.pengguna(&["platform_admin"]).await;
    let nama = nama_unik("PETA_KUNCI");
    let (_, akun) = u.akun(pa, &nama).await;
    let nilai = "kunci-akun-sintetis-77aa";
    let global = "kunci-global-sintetis-55bb";

    // The override needs a global name to override.
    let (st, _, j) = u
        .kirim(
            Method::PUT,
            &jalur_akun(akun, &nama),
            Some(&c),
            Some(ASAL),
            Some(isi(nilai)),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{j}");
    assert_eq!(
        kode_validasi(&j),
        [("nama".to_owned(), "does_not_exist".to_owned())]
    );
    u.kirim(
        Method::PUT,
        &jalur(&nama),
        Some(&c),
        Some(ASAL),
        Some(isi(global)),
    )
    .await;

    let (st, h, _) = u
        .kirim(
            Method::PUT,
            &jalur_akun(akun, &nama),
            Some(&c),
            Some(ASAL),
            Some(isi(nilai)),
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    no_store(&h);

    // Sealed with the account AAD: it opens under `upstream_pool:<id>:<nama>` and not under the bare name.
    let brankas = Brankas::dari_isi_kek(KEK_HEX).unwrap();
    let mut amplop = u
        .amplop_override(akun, &nama)
        .await
        .expect("baris override");
    amplop.nama = aad_upstream_pool(akun, &nama);
    assert_eq!(brankas.dekripsi(&amplop).unwrap().expose(), nilai);
    amplop.nama = nama.clone();
    assert!(
        brankas.dekripsi(&amplop).is_err(),
        "nama telanjang tidak membuka"
    );
    assert!(
        !amplop
            .ciphertext
            .windows(nilai.len())
            .any(|w| w == nilai.as_bytes()),
        "ciphertext tidak memuat plaintext"
    );

    // The list names and versions, plus what the provider template references; no value.
    let (st, h, j) = u
        .kirim(
            Method::GET,
            &format!("{UPSTREAM_POOLS}/{akun}/secrets"),
            Some(&c),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    no_store(&h);
    assert_eq!(j["ditimpa"].as_array().unwrap().len(), 1);
    assert_eq!(j["ditimpa"][0]["nama_secret"], nama.as_str());
    assert_eq!(j["ditimpa"][0]["secret_versi"], 1);
    assert!(j["ditimpa"][0]["diubah_at"].is_string());
    assert_eq!(j["dirujuk_template"], json!(["LAIN_SINTETIS", nama]));
    for nilai_rahasia in [nilai, global] {
        assert!(
            !j.to_string().contains(nilai_rahasia),
            "nilai di daftar: {j}"
        );
    }

    // A second write bumps the version.
    let (st, _, _) = u
        .kirim(
            Method::PUT,
            &jalur_akun(akun, &nama),
            Some(&c),
            Some(ASAL),
            Some(isi("kunci-akun-sintetis-kedua")),
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (_, _, j) = u
        .kirim(
            Method::GET,
            &format!("{UPSTREAM_POOLS}/{akun}/secrets"),
            Some(&c),
            None,
            None,
        )
        .await;
    assert_eq!(j["ditimpa"][0]["secret_versi"], 2);

    let (st, h, _) = u
        .kirim(
            Method::DELETE,
            &jalur_akun(akun, &nama),
            Some(&c),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    no_store(&h);
    assert!(u.amplop_override(akun, &nama).await.is_none());
    let (st, _, _) = u
        .kirim(
            Method::DELETE,
            &jalur_akun(akun, &nama),
            Some(&c),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "tidak ada override lagi");

    // Audit: one row per write, the account as entity, names and versions only.
    let audit = u.audit_override(akun).await;
    assert_eq!(
        audit.iter().map(|a| a.0.as_str()).collect::<Vec<_>>(),
        ["buat", "ubah", "cabut"]
    );
    let teks = format!("{audit:?}");
    for rahasia in [nilai, "kunci-akun-sintetis-kedua", global] {
        assert!(
            !teks.contains(rahasia),
            "nilai di audit_konfigurasi: {teks}"
        );
    }
    assert_eq!(audit[0].2["nama_secret"], nama.as_str());
    assert_eq!(audit[1].2["secret_versi"], 2);

    let log = String::from_utf8(penyangga.0.lock().unwrap().clone()).unwrap();
    for rahasia in [nilai, "kunci-akun-sintetis-kedua", global] {
        assert!(!log.contains(rahasia), "nilai di log aplikasi");
    }
    u.bersihkan(&nama).await;
}

#[tokio::test]
#[ignore]
async fn override_akun_nama_pool_dan_peran_divalidasi() {
    let u = siapkan().await;
    let (pa, c) = u.pengguna(&["platform_admin"]).await;
    let (_, auditor) = u.pengguna(&["auditor"]).await;
    let (_, operator) = u.pengguna(&["operator"]).await;
    let nama = nama_unik("VALIDASI");
    let (_, akun) = u.akun(pa, &nama).await;
    u.kirim(
        Method::PUT,
        &jalur(&nama),
        Some(&c),
        Some(ASAL),
        Some(isi("global-sintetis")),
    )
    .await;

    // Unknown pool: 404 on every operation, nothing written.
    let hantu = Uuid::now_v7();
    for (m, p, b) in [
        (Method::PUT, jalur_akun(hantu, &nama), Some(isi("x"))),
        (Method::DELETE, jalur_akun(hantu, &nama), None),
        (
            Method::GET,
            format!("{UPSTREAM_POOLS}/{hantu}/secrets"),
            None,
        ),
        (
            Method::GET,
            format!("{UPSTREAM_POOLS}/{hantu}/kesehatan"),
            None,
        ),
    ] {
        let (st, _, _) = u.kirim(m.clone(), &p, Some(&c), Some(ASAL), b).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "{m} {p}");
    }
    // A name that cannot be a placeholder key is 422 and nothing is stored.
    let (st, _, j) = u
        .kirim(
            Method::PUT,
            &jalur_akun(akun, "1mulai"),
            Some(&c),
            Some(ASAL),
            Some(isi("x")),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        kode_validasi(&j),
        [("nama".to_owned(), "string_pattern_mismatch".to_owned())]
    );
    // The body is `{"nilai": ...}` only.
    let (st, _, _) = u
        .kirim(
            Method::PUT,
            &jalur_akun(akun, &nama),
            Some(&c),
            Some(ASAL),
            Some(json!({"nilai": "x", "lain": 1})),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(u.amplop_override(akun, &nama).await.is_none());

    // Write operations are platform admin only; the list too. Health is also open to the operator.
    for peran in [&auditor, &operator] {
        for (m, p, b) in [
            (Method::PUT, jalur_akun(akun, &nama), Some(isi("x"))),
            (Method::DELETE, jalur_akun(akun, &nama), None),
            (
                Method::GET,
                format!("{UPSTREAM_POOLS}/{akun}/secrets"),
                None,
            ),
        ] {
            let (st, _, _) = u.kirim(m.clone(), &p, Some(peran), Some(ASAL), b).await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{m} {p}");
        }
    }
    let (st, _, _) = u
        .kirim(
            Method::GET,
            &format!("{UPSTREAM_POOLS}/{akun}/kesehatan"),
            Some(&auditor),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "auditor tidak membaca kesehatan");
    let (st, _, _) = u
        .kirim(
            Method::GET,
            &format!("{UPSTREAM_POOLS}/{akun}/kesehatan"),
            Some(&operator),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "operator membaca kesehatan");
    for (m, p) in [
        (Method::PUT, jalur_akun(akun, &nama)),
        (Method::GET, format!("{UPSTREAM_POOLS}/{akun}/secrets")),
        (Method::GET, format!("{UPSTREAM_POOLS}/{akun}/kesehatan")),
    ] {
        let (st, _, _) = u.kirim(m.clone(), &p, None, Some(ASAL), None).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{m} {p}");
    }
    let (st, _, _) = u
        .kirim(
            Method::PUT,
            &jalur_akun(akun, &nama),
            Some(&c),
            Some("https://asing.example"),
            Some(isi("x")),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "Origin asing");
    assert!(u.amplop_override(akun, &nama).await.is_none());
    u.bersihkan(&nama).await;
}

/// Step-up (ADR-0011): a user with TOTP and no fresh stamp gets 403 `mfa_diperlukan` on both writes, and
/// nothing changes. A user without TOTP passes, as for `putSecret`.
#[tokio::test]
#[ignore]
async fn override_akun_tulis_butuh_mfa_segar() {
    let u = siapkan().await;
    let (pa, c) = u.pengguna(&["platform_admin"]).await;
    let nama = nama_unik("MFA");
    let (_, akun) = u.akun(pa, &nama).await;
    u.kirim(
        Method::PUT,
        &jalur(&nama),
        Some(&c),
        Some(ASAL),
        Some(isi("global-sintetis")),
    )
    .await;
    let basi = u.pengguna_totp_basi("platform_admin").await;

    let (st, _, j) = u
        .kirim(
            Method::PUT,
            &jalur_akun(akun, &nama),
            Some(&basi),
            Some(ASAL),
            Some(isi("x")),
        )
        .await;
    assert_eq!(
        (st, kode_galat(&j).as_deref()),
        (StatusCode::FORBIDDEN, Some("mfa_required"))
    );
    assert!(u.amplop_override(akun, &nama).await.is_none());

    // A real override exists so that the delete has something to protect.
    u.kirim(
        Method::PUT,
        &jalur_akun(akun, &nama),
        Some(&c),
        Some(ASAL),
        Some(isi("akun-sintetis")),
    )
    .await;
    let (st, _, j) = u
        .kirim(
            Method::DELETE,
            &jalur_akun(akun, &nama),
            Some(&basi),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(
        (st, kode_galat(&j).as_deref()),
        (StatusCode::FORBIDDEN, Some("mfa_required"))
    );
    assert!(
        u.amplop_override(akun, &nama).await.is_some(),
        "override tetap ada"
    );
    // The reads need no step-up.
    let (st, _, _) = u
        .kirim(
            Method::GET,
            &format!("{UPSTREAM_POOLS}/{akun}/secrets"),
            Some(&basi),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    u.bersihkan(&nama).await;
}

/// `deleteSecret` refuses while an account overrides the name; after the override goes it works.
#[tokio::test]
#[ignore]
async fn delete_secret_global_409_selama_ada_override() {
    let u = siapkan().await;
    let (_, c) = u.pengguna(&["platform_admin"]).await;
    let nama = nama_unik("DITIMPA");
    let provider = Uuid::now_v7();
    sqlx::query("INSERT INTO provider (provider_id, nama) VALUES ($1, $2)")
        .bind(provider)
        .bind(format!("prov-{}", provider.simple()))
        .execute(&u.su)
        .await
        .unwrap();
    let akun = u.upstream_pool(provider).await;
    u.kirim(
        Method::PUT,
        &jalur(&nama),
        Some(&c),
        Some(ASAL),
        Some(isi("global-sintetis")),
    )
    .await;
    u.kirim(
        Method::PUT,
        &jalur_akun(akun, &nama),
        Some(&c),
        Some(ASAL),
        Some(isi("akun-sintetis")),
    )
    .await;

    let (st, _, j) = u
        .kirim(Method::DELETE, &jalur(&nama), Some(&c), Some(ASAL), None)
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{j}");
    assert_eq!(kode_galat(&j).as_deref(), Some("secret_in_use"));
    assert!(!j.to_string().contains("akun-sintetis") && !j.to_string().contains("global-sintetis"));
    assert!(u.versi(&nama).await.is_some(), "secret global tetap ada");

    u.kirim(
        Method::DELETE,
        &jalur_akun(akun, &nama),
        Some(&c),
        Some(ASAL),
        None,
    )
    .await;
    let (st, _, _) = u
        .kirim(Method::DELETE, &jalur(&nama), Some(&c), Some(ASAL), None)
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    u.bersihkan(&nama).await;
}

/// A new or removed override starts the account's breaker afresh (D2 butir 9): the `pr:sehat` key goes.
/// Redis unreachable: the write still succeeds (best effort) and the audit row is there.
#[tokio::test]
#[ignore]
async fn override_akun_menghapus_sehat_dan_tidak_gagal_bila_redis_mati() {
    let u = siapkan().await;
    let (pa, c) = u.pengguna(&["platform_admin"]).await;
    let nama = nama_unik("SEHAT");
    let (_, akun) = u.akun(pa, &nama).await;
    u.kirim(
        Method::PUT,
        &jalur(&nama),
        Some(&c),
        Some(ASAL),
        Some(isi("global-sintetis")),
    )
    .await;

    let r = redis_koneksi().await;
    let sebar = |mut r: redis::aio::MultiplexedConnection| async move {
        redis::cmd("HSET")
            .arg(kunci_sehat(akun))
            .arg(&[
                "k",
                "terbuka",
                "s",
                "9999999999999999",
                "g",
                "5",
                "a",
                "auth",
            ])
            .query_async::<()>(&mut r)
            .await
            .unwrap();
    };
    let ada = |mut r: redis::aio::MultiplexedConnection| async move {
        redis::cmd("EXISTS")
            .arg(kunci_sehat(akun))
            .query_async::<i64>(&mut r)
            .await
            .unwrap()
    };
    sebar(r.clone()).await;
    assert_eq!(ada(r.clone()).await, 1);
    let (st, _, _) = u
        .kirim(
            Method::PUT,
            &jalur_akun(akun, &nama),
            Some(&c),
            Some(ASAL),
            Some(isi("akun-sintetis")),
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    assert_eq!(ada(r.clone()).await, 0, "put menghapus pr:sehat");

    sebar(r.clone()).await;
    let (st, _, _) = u
        .kirim(
            Method::DELETE,
            &jalur_akun(akun, &nama),
            Some(&c),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    assert_eq!(ada(r.clone()).await, 0, "delete menghapus pr:sehat");

    // Redis down: the health read is 503, the write still goes through.
    let mati = siapkan_dengan_redis("redis://127.0.0.1:1/".to_owned()).await;
    let (st, _, _) = mati
        .kirim(
            Method::GET,
            &format!("{UPSTREAM_POOLS}/{akun}/kesehatan"),
            Some(&c),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    let (st, _, _) = mati
        .kirim(
            Method::PUT,
            &jalur_akun(akun, &nama),
            Some(&c),
            Some(ASAL),
            Some(isi("akun-sintetis-2")),
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT, "hapus_sehat best-effort");
    assert!(mati.amplop_override(akun, &nama).await.is_some());
    assert_eq!(
        mati.audit_override(akun).await.len(),
        3,
        "buat, cabut, buat"
    );
    u.bersihkan(&nama).await;
}

/// The health read maps every state of the account, and a key that is missing is a closed account.
#[tokio::test]
#[ignore]
async fn kesehatan_akun_memetakan_setiap_keadaan() {
    let u = siapkan().await;
    let (pa, c) = u.pengguna(&["platform_admin"]).await;
    let (_, akun) = u.akun(pa, "TIDAK_DIPAKAI").await;
    let mut r = redis_koneksi().await;
    let url = format!("{UPSTREAM_POOLS}/{akun}/kesehatan");

    let (st, h, j) = u.kirim(Method::GET, &url, Some(&c), None, None).await;
    assert_eq!(st, StatusCode::OK);
    no_store(&h);
    assert_eq!(
        j,
        json!({"keadaan": "tertutup", "sampai": null, "alasan": null, "gagal_beruntun": 0})
    );

    // `s` is epoch microseconds: 2026-11-05 09:05:00 UTC.
    let sampai_us: i64 = 1_793_869_500_000_000;
    let sampai_iso = DateTime::from_timestamp_micros(sampai_us).unwrap();
    for (keadaan, alasan, gagal) in [
        ("istirahat", "rate_limit", 0),
        ("terbuka", "auth", 5),
        ("setengah_terbuka", "gagal_sementara", 5),
    ] {
        redis::cmd("DEL")
            .arg(kunci_sehat(akun))
            .query_async::<()>(&mut r)
            .await
            .unwrap();
        redis::cmd("HSET")
            .arg(kunci_sehat(akun))
            .arg(&[
                "k",
                keadaan,
                "s",
                &sampai_us.to_string(),
                "g",
                &gagal.to_string(),
                "a",
                alasan,
            ])
            .query_async::<()>(&mut r)
            .await
            .unwrap();
        let (st, _, j) = u.kirim(Method::GET, &url, Some(&c), None, None).await;
        assert_eq!(st, StatusCode::OK, "{keadaan}");
        assert_eq!(j["keadaan"], keadaan);
        assert_eq!(j["alasan"], alasan);
        assert_eq!(j["gagal_beruntun"], gagal);
        let diterima: DateTime<Utc> = j["sampai"].as_str().unwrap().parse().unwrap();
        assert_eq!(diterima, sampai_iso, "{keadaan}");
    }
    redis::cmd("DEL")
        .arg(kunci_sehat(akun))
        .query_async::<()>(&mut r)
        .await
        .unwrap();
}

// ---------------------------------------------------------------- concurrent writes (review N5, N6)

impl Uji {
    /// Wait (bounded poll on a condition, no fixed sleep) until a session whose current statement contains `potongan` is
    /// waiting for a lock: the request under test has reached the row the test holds.
    async fn tunggu_terblokir(&self, potongan: &str) {
        for _ in 0..200 {
            let n: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity WHERE wait_event_type = 'Lock' AND query LIKE $1",
            )
            .bind(format!("%{potongan}%"))
            .fetch_one(&self.su)
            .await
            .unwrap();
            if n > 0 {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("tidak ada sesi yang menunggu kunci pada {potongan}");
    }
}

/// `deleteSecret` decides on the overrides inside its transaction, after it holds the global row. An override committed
/// while the delete waits for that row is seen: 409 `secret_dipakai`, not a foreign-key failure answered as 503.
#[tokio::test]
#[ignore]
async fn delete_secret_global_membaca_override_setelah_kunci_baris() {
    let u = Arc::new(siapkan().await);
    let (pa, c) = u.pengguna(&["platform_admin"]).await;
    let nama = nama_unik("BALAP_HAPUS");
    let provider = Uuid::now_v7();
    sqlx::query("INSERT INTO provider (provider_id, nama) VALUES ($1, $2)")
        .bind(provider)
        .bind(format!("prov-{}", provider.simple()))
        .execute(&u.su)
        .await
        .unwrap();
    let akun = u.upstream_pool(provider).await;
    let (st, _, j) = u
        .kirim(
            Method::PUT,
            &jalur(&nama),
            Some(&c),
            Some(ASAL),
            Some(isi("global-sintetis")),
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT, "{j}");

    // An override that is inserted but not committed holds a FOR KEY SHARE lock on the global row.
    let mut tahan = u.su.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO upstream_pool_secret (upstream_pool_id, nama_secret, secret_ciphertext, \
         secret_dek_terbungkus, secret_nonce, kek_id, diubah_oleh) VALUES ($1, $2, \
         decode(repeat('aa', 8), 'hex'), decode(repeat('bb', 60), 'hex'), decode(repeat('cc', 12), 'hex'), 'kek-uji', $3)",
    )
    .bind(akun)
    .bind(&nama)
    .bind(pa)
    .execute(&mut *tahan)
    .await
    .unwrap();

    let hapus = {
        let (u, c, jalan) = (Arc::clone(&u), c.clone(), jalur(&nama));
        tokio::spawn(async move {
            u.kirim(Method::DELETE, &jalan, Some(&c), Some(ASAL), None)
                .await
        })
    };
    u.tunggu_terblokir("FROM provider_secret WHERE nama_secret")
        .await;
    tahan.commit().await.unwrap();

    let (st, _, j) = hapus.await.unwrap();
    assert_eq!(st, StatusCode::CONFLICT, "{j}");
    assert_eq!(kode_galat(&j).as_deref(), Some("secret_in_use"));
    assert!(u.versi(&nama).await.is_some(), "secret global tetap ada");
    u.bersihkan(&nama).await;
}

/// Two first writes of the same override: the second one meets the row the first inserted. It must replace it (version 2),
/// not fail on the primary key and answer 503.
#[tokio::test]
#[ignore]
async fn put_override_pertama_bersamaan_menjadi_versi_dua() {
    let u = Arc::new(siapkan().await);
    let (pa, c) = u.pengguna(&["platform_admin"]).await;
    let nama = nama_unik("BALAP_AKUN");
    let provider = Uuid::now_v7();
    sqlx::query("INSERT INTO provider (provider_id, nama) VALUES ($1, $2)")
        .bind(provider)
        .bind(format!("prov-{}", provider.simple()))
        .execute(&u.su)
        .await
        .unwrap();
    let akun = u.upstream_pool(provider).await;
    let (st, _, j) = u
        .kirim(
            Method::PUT,
            &jalur(&nama),
            Some(&c),
            Some(ASAL),
            Some(isi("global-sintetis")),
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT, "{j}");

    // The first writer: inserted, not yet committed.
    let mut pertama = u.su.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO upstream_pool_secret (upstream_pool_id, nama_secret, secret_ciphertext, \
         secret_dek_terbungkus, secret_nonce, kek_id, diubah_oleh) VALUES ($1, $2, \
         decode(repeat('aa', 8), 'hex'), decode(repeat('bb', 60), 'hex'), decode(repeat('cc', 12), 'hex'), 'kek-uji', $3)",
    )
    .bind(akun)
    .bind(&nama)
    .bind(pa)
    .execute(&mut *pertama)
    .await
    .unwrap();

    let kedua = {
        let (u, c, jalan) = (Arc::clone(&u), c.clone(), jalur_akun(akun, &nama));
        tokio::spawn(async move {
            u.kirim(
                Method::PUT,
                &jalan,
                Some(&c),
                Some(ASAL),
                Some(isi("akun-sintetis")),
            )
            .await
        })
    };
    u.tunggu_terblokir("INTO upstream_pool_secret").await;
    pertama.commit().await.unwrap();

    let (st, _, j) = kedua.await.unwrap();
    assert_eq!(st, StatusCode::NO_CONTENT, "{j}");
    let versi: i32 = sqlx::query_scalar(
        "SELECT secret_versi FROM upstream_pool_secret WHERE upstream_pool_id = $1 AND nama_secret = $2",
    )
    .bind(akun)
    .bind(&nama)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(versi, 2);
    let audit = u.audit_override(akun).await;
    assert_eq!(audit.len(), 1, "{audit:?}");
    assert_eq!(audit[0].0, "ubah");
    assert_eq!(audit[0].1["secret_versi"], 1);
    assert_eq!(audit[0].2["secret_versi"], 2);
    u.bersihkan(&nama).await;
}

/// The same for the global secret: a first write that meets the row of a concurrent first write replaces it.
#[tokio::test]
#[ignore]
async fn put_secret_global_pertama_bersamaan_menjadi_versi_dua() {
    let u = Arc::new(siapkan().await);
    let (pa, c) = u.pengguna(&["platform_admin"]).await;
    let nama = nama_unik("BALAP_GLOBAL");

    let mut pertama = u.su.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO provider_secret (nama_secret, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, \
         diubah_oleh) VALUES ($1, decode(repeat('aa', 8), 'hex'), decode(repeat('bb', 60), 'hex'), \
         decode(repeat('cc', 12), 'hex'), 'kek-uji', $2)",
    )
    .bind(&nama)
    .bind(pa)
    .execute(&mut *pertama)
    .await
    .unwrap();

    let kedua = {
        let (u, c, jalan) = (Arc::clone(&u), c.clone(), jalur(&nama));
        tokio::spawn(async move {
            u.kirim(
                Method::PUT,
                &jalan,
                Some(&c),
                Some(ASAL),
                Some(isi("global-sintetis")),
            )
            .await
        })
    };
    u.tunggu_terblokir("INTO provider_secret").await;
    pertama.commit().await.unwrap();

    let (st, _, j) = kedua.await.unwrap();
    assert_eq!(st, StatusCode::NO_CONTENT, "{j}");
    assert_eq!(u.versi(&nama).await, Some(2));
    let audit = u.audit_konfigurasi(&nama).await;
    assert_eq!(audit.len(), 1, "{audit:?}");
    assert_eq!(audit[0].0, "ubah");
    u.bersihkan(&nama).await;
}

/// `loc` of an error item joined with `/` (`["peran", 0, "berlaku_sampai"]` is
/// `peran/0/berlaku_sampai`).
fn loc_jalur(e: &Value) -> String {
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
