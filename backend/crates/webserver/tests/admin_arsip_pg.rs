//! Restore arsip untuk auditor lewat HTTP terhadap PostgreSQL asli (BE-4): `createArsipRestore` dan
//! `listArsipRestore`. Dijalankan oleh `make -C backend uji-pg`; `#[ignore]` karena butuh
//! `POOLROUTER_TEST_DATABASE_URL`.
//!
//! Router yang diuji adalah router admin produksi (`admin::sesi::router`) dengan cookie sesi dan `Origin` asli,
//! terhubung sebagai `pr_admin_api`. Fixture dan pemeriksaan tabel memakai URL superuser. Setiap uji membuat provider
//! dan pengguna sendiri, jadi database yang dipakai bersama tidak saling mengganggu. NIK semuanya sintetis.
//!
//! Yang dibuktikan: hanya auditor, step-up MFA, rentang divalidasi di handler (bukan oleh trigger), tidak ada NIK utuh
//! di respons, tabel permintaan, maupun audit, HMAC-nya berkunci dan berversi, dan daftar hanya milik pemanggil.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use poolrouter_core::admin::sesi_store::SesiStore;
use poolrouter_core::admin::{AsalUi, Nik, TokenSesi};
use poolrouter_core::arsip::VersiKunciHmac;
use poolrouter_core::nik_hmac::{KunciNikHmac, nik_hmac};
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
const KUNCI_NIK: &str = "kunci-nik-hmac-sintetis-dengan-panjang-cukup-aman";
const RESTORE: &str = "/admin/v1/auditor/arsip/restore";
const ALASAN: &str = "Audit aduan sintetis restore arsip";

fn env(nama: &str) -> String {
    std::env::var(nama)
        .unwrap_or_else(|_| panic!("{nama} belum diset; jalankan lewat `make -C backend uji-pg`"))
}

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 17, 9, 0, 0).unwrap()
}

/// NIK sintetis unik per panggilan (awalan `00`).
fn nik_sintetis() -> String {
    let n = Uuid::now_v7().as_u128() % 100_000_000_000_000;
    format!("00{n:014}")
}

fn hmac_diharapkan(nik: &str, versi: i32) -> String {
    let kunci = KunciNikHmac::dari_secret(KUNCI_NIK).unwrap();
    nik_hmac(
        &kunci,
        VersiKunciHmac::baru(versi).unwrap(),
        &Nik::parse(nik).unwrap(),
    )
    .unwrap()
    .as_str()
    .to_owned()
}

fn tanggal(hari_lalu: i64) -> NaiveDate {
    (Utc::now() - Duration::days(hari_lalu)).date_naive()
}

struct Uji {
    app: Router,
    pool: PgPool,
    su: PgPool,
}

async fn siapkan_dengan(kunci: bool) -> Uji {
    let pool = PgPool::connect(&env("POOLROUTER_TEST_DATABASE_URL"))
        .await
        .expect("database");
    let su = PgPool::connect(&env("POOLROUTER_TEST_DATABASE_URL_SU"))
        .await
        .expect("database su");
    let redis = env("POOLROUTER_TEST_REDIS");
    let mut state = AdminState::baru(
        pool.clone(),
        AsalUi::baru(ASAL).unwrap(),
        PembatasLogin::baru(redis::Client::open(redis.clone()).unwrap(), KUNCI_HMAC),
        Brankas::dari_isi_kek(KEK_HEX).unwrap(),
        redis::Client::open(redis).unwrap(),
    )
    .dengan_jam(Arc::new(t0));
    if kunci {
        state = state.dengan_kunci_nik(KunciNikHmac::dari_secret(KUNCI_NIK).unwrap());
    }
    let app = router(state).layer(MockConnectInfo(SocketAddr::from(([203, 0, 113, 9], 4000))));
    Uji { app, pool, su }
}

async fn siapkan() -> Uji {
    siapkan_dengan(true).await
}

impl Uji {
    async fn kirim_dari(
        &self,
        method: Method,
        path: &str,
        cookie: Option<&str>,
        asal: &str,
        body: Option<Value>,
    ) -> (StatusCode, HeaderMap, Vec<u8>) {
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
        let bytes = to_bytes(res.into_body(), 1 << 20).await.unwrap().to_vec();
        (status, headers, bytes)
    }

    /// Kirim dengan Origin sah; respons selalu no-store.
    async fn kirim(
        &self,
        method: Method,
        path: &str,
        cookie: &str,
        body: Option<Value>,
    ) -> (StatusCode, Vec<u8>) {
        let (s, h, b) = self
            .kirim_dari(method, path, Some(cookie), ASAL, body)
            .await;
        assert_eq!(
            h.get(header::CACHE_CONTROL).map(|v| v.to_str().unwrap()),
            Some("no-store")
        );
        (s, b)
    }

    async fn json(
        &self,
        method: Method,
        path: &str,
        cookie: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let (s, b) = self.kirim(method, path, cookie, body).await;
        (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
    }

    async fn user(&self, uid: Uuid, client_id: Option<Uuid>) {
        sqlx::query("INSERT INTO admin_user (pengguna_id, username, password_hash, client_id) VALUES ($1, $2, 'x', $3)")
            .bind(uid)
            .bind(format!("sintetis-{}", uid.simple()))
            .bind(client_id)
            .execute(&self.pool)
            .await
            .unwrap();
    }

    /// Pengguna dengan satu peran dan sesi. `mfa`: sesi yang lulus langkah MFA sekarang.
    async fn pengguna(&self, peran: &str, mfa: bool) -> (Uuid, String) {
        let uid = Uuid::now_v7();
        let klien = if peran == "client_owner" {
            let cid = Uuid::now_v7();
            sqlx::query("INSERT INTO client (client_id, nama, limiter_penolakan_burst, limiter_penolakan_isi_ulang_per_detik) VALUES ($1, $2, 20, 1.0)")
                .bind(cid)
                .bind(format!("klien-{}", cid.simple()))
                .execute(&self.pool)
                .await
                .unwrap();
            Some(cid)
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
        sqlx::query("INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, disetujui_oleh) VALUES ($1, $2, coalesce($3, $1), $4)")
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

    async fn auditor(&self) -> (Uuid, String) {
        self.pengguna("auditor", true).await
    }

    async fn provider(&self) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO provider (provider_id, nama, data_balikan_aktif) VALUES ($1, $2, false)",
        )
        .bind(id)
        .bind(format!("prov-arsip-{}", id.simple()))
        .execute(&self.su)
        .await
        .unwrap();
        id
    }

    /// Manifest `terverifikasi` untuk satu unit.
    async fn manifest(&self, provider: Uuid, tgl: NaiveDate, versi: i32) {
        sqlx::query(
            "INSERT INTO arsip_manifest (manifest_id, tabel_sumber, provider_id, tanggal_wib, objek_kunci, format, versi_contract, jumlah_baris,
                kode_transaksi_min, kode_transaksi_maks, sha256, ukuran_byte, kunci_hmac_versi, nik_mode, payload_mode, status, diverifikasi_at)
             VALUES ($1, 'transaction_log', $2, $3, $4, 'parquet-zstd-1', '0.9.5', 1, $5, $5, repeat('a', 64), 10, $6, 'plaintext', 'plaintext',
                'terverifikasi', now())",
        )
        .bind(Uuid::now_v7())
        .bind(provider)
        .bind(tgl)
        .bind(format!("arsip/uji/{provider}/{tgl}.parquet"))
        .bind(Uuid::now_v7())
        .bind(versi)
        .execute(&self.su)
        .await
        .unwrap();
    }

    async fn jumlah_ditolak(&self, uid: Uuid) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM audit_akses WHERE pengguna_id = $1 AND aksi = 'akses_ditolak' AND hasil = 'ditolak'")
            .bind(uid)
            .fetch_one(&self.su)
            .await
            .unwrap()
    }

    async fn jumlah_permintaan(&self, uid: Uuid) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM arsip_restore_permintaan WHERE diminta_oleh = $1")
            .bind(uid)
            .fetch_one(&self.su)
            .await
            .unwrap()
    }

    async fn jumlah_minta_audit(&self, uid: Uuid) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM audit_akses WHERE pengguna_id = $1 AND aksi = 'minta_restore'",
        )
        .bind(uid)
        .fetch_one(&self.su)
        .await
        .unwrap()
    }
}

fn kode_masalah(j: &Value) -> Option<&str> {
    j["code"].as_str()
}

fn badan(provider: Uuid, dari: NaiveDate, sampai: NaiveDate, nik: Option<&str>) -> Value {
    let mut b = json!({"provider_id": provider, "dari": dari, "sampai": sampai, "alasan": ALASAN});
    if let Some(n) = nik {
        b["nik"] = json!(n);
    }
    b
}

// ---------------------------------------------------------------------------
// peran, sesi, Origin, step-up MFA
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore]
async fn hanya_auditor_peran_lain_403_dengan_baris_akses_ditolak_dan_tanpa_sesi_401() {
    let u = siapkan().await;
    let p = u.provider().await;
    for peran in ["platform_admin", "operator", "client_owner"] {
        let (uid, c) = u.pengguna(peran, true).await;
        let sebelum = u.jumlah_ditolak(uid).await;
        let (st, j) = u
            .json(
                Method::POST,
                RESTORE,
                &c,
                Some(badan(p, tanggal(130), tanggal(129), None)),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{peran}");
        assert_eq!(kode_masalah(&j), Some("forbidden"), "{peran}");
        let (st, j) = u.json(Method::GET, RESTORE, &c, None).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{peran} daftar");
        assert_eq!(kode_masalah(&j), Some("forbidden"));
        assert_eq!(
            u.jumlah_ditolak(uid).await,
            sebelum + 2,
            "{peran}: satu baris akses_ditolak per penolakan"
        );
        assert_eq!(u.jumlah_permintaan(uid).await, 0);
        assert_eq!(
            u.jumlah_minta_audit(uid).await,
            0,
            "penolakan tidak menulis minta_restore"
        );
    }
    for (m, b) in [
        (
            Method::POST,
            Some(badan(p, tanggal(130), tanggal(129), None)),
        ),
        (Method::GET, None),
    ] {
        let (st, _, bytes) = u.kirim_dari(m, RESTORE, None, ASAL, b).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        assert!(!String::from_utf8_lossy(&bytes).contains("restore_id"));
    }
}

#[tokio::test]
#[ignore]
async fn origin_asing_ditolak_sebelum_menyentuh_sesi() {
    let u = siapkan().await;
    let (uid, c) = u.auditor().await;
    let p = u.provider().await;
    let (st, _, bytes) = u
        .kirim_dari(
            Method::POST,
            RESTORE,
            Some(&c),
            "https://asing.example",
            Some(badan(p, tanggal(130), tanggal(129), None)),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let j: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(kode_masalah(&j), Some("invalid_origin"));
    assert_eq!(u.jumlah_permintaan(uid).await, 0);
    assert_eq!(
        u.jumlah_ditolak(uid).await,
        0,
        "Origin asing tidak menulis audit"
    );
}

#[tokio::test]
#[ignore]
async fn step_up_mfa_diperlukan_bila_auditor_punya_totp_dan_tidak_segar() {
    let u = siapkan().await;
    let p = u.provider().await;
    // an auditor with TOTP enrolled and a session without a fresh stamp
    let (uid, c) = u.pengguna("auditor", false).await;
    sqlx::query(
        "INSERT INTO pengguna_mfa (pengguna_id, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, status, dikonfirmasi_at)
         VALUES ($1, '\\xaa', '\\xbb', '\\xcc', 'kek-uji', 'aktif', now())",
    )
    .bind(uid)
    .execute(&u.su)
    .await
    .unwrap();
    let (st, j) = u
        .json(
            Method::POST,
            RESTORE,
            &c,
            Some(badan(p, tanggal(130), tanggal(129), None)),
        )
        .await;
    assert_eq!(
        (st, kode_masalah(&j)),
        (StatusCode::FORBIDDEN, Some("mfa_required"))
    );
    // S0: reading the status of your own restores is not a step-up operation (it shows a masked NIK and counts, and the
    // list is the page the auditor polls); only creating a restore is
    let (st, j) = u.json(Method::GET, RESTORE, &c, None).await;
    assert_eq!(
        (st, kode_masalah(&j)),
        (StatusCode::OK, None),
        "listArsipRestore tanpa step-up"
    );
    assert_eq!(u.jumlah_permintaan(uid).await, 0);

    // after the step-up the same call works
    let (uid2, c2) = u.pengguna("auditor", true).await;
    let (st, _) = u
        .json(
            Method::POST,
            RESTORE,
            &c2,
            Some(badan(p, tanggal(130), tanggal(129), None)),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    assert_eq!(u.jumlah_permintaan(uid2).await, 1);
}

// ---------------------------------------------------------------------------
// createArsipRestore
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore]
async fn permintaan_dengan_nik_menyimpan_hmac_berkunci_dan_tidak_ada_nik_utuh_di_mana_pun() {
    let u = siapkan().await;
    let (uid, c) = u.auditor().await;
    let p = u.provider().await;
    u.manifest(p, tanggal(130), 1).await;
    u.manifest(p, tanggal(129), 1).await;
    let nik = nik_sintetis();

    let (st, bytes) = u
        .kirim(
            Method::POST,
            RESTORE,
            &c,
            Some(badan(p, tanggal(131), tanggal(128), Some(&nik))),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::ACCEPTED,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let j: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(j["status"], "antre");
    let id: Uuid = j["restore_id"].as_str().unwrap().parse().unwrap();
    assert!(
        !String::from_utf8_lossy(&bytes).contains(&nik),
        "respons tanpa NIK"
    );

    // the request: one keyed HMAC per key version of the range, the last four digits, status antre
    let r = sqlx::query_as::<_, (String, Value, Option<String>, Uuid, Uuid)>(
        "SELECT status, nik_hmac_per_versi, nik_tersamar::text, diminta_oleh, audit_id FROM arsip_restore_permintaan WHERE restore_id = $1",
    )
    .bind(id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(r.0, "antre");
    assert_eq!(
        r.1,
        json!([{"versi": 1, "hmac": hmac_diharapkan(&nik, 1)}]),
        "HMAC berkunci dan berversi, bukan SHA-256 polos"
    );
    assert_eq!(r.2.as_deref(), Some(&nik[12..]));
    assert_eq!(r.3, uid);

    // one minta_restore audit row, in the same transaction, with the reason and the masked NIK
    let a = sqlx::query_as::<_, (Uuid, String, Option<String>, Option<String>, Option<i32>, Option<Uuid>, String)>(
        "SELECT audit_id, alasan, nik_hmac, nik_tersamar, kunci_hmac_versi, target_restore_id, tampilan_nik FROM audit_akses WHERE pengguna_id = $1 AND aksi = 'minta_restore'",
    )
    .bind(uid)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(a.0, r.4);
    assert_eq!(a.1, ALASAN);
    assert_eq!(a.2.as_deref(), Some(hmac_diharapkan(&nik, 1).as_str()));
    assert_eq!(
        a.3.as_deref(),
        Some(format!("************{}", &nik[12..]).as_str())
    );
    assert_eq!((a.4, a.5, a.6.as_str()), (Some(1), Some(id), "tidak_ada"));

    // not one full NIK in the request table or the audit table
    let n: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM arsip_restore_permintaan r WHERE r::text LIKE '%' || $1 || '%')
              + (SELECT count(*) FROM audit_akses a WHERE a::text LIKE '%' || $1 || '%')",
    )
    .bind(&nik)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(n, 0, "NIK utuh tidak boleh ada di permintaan maupun audit");
    // and the list repeats neither the NIK nor its HMAC
    let (st, bytes) = u.kirim(Method::GET, RESTORE, &c, None).await;
    assert_eq!(st, StatusCode::OK);
    let teks = String::from_utf8_lossy(&bytes);
    assert!(!teks.contains(&nik) && !teks.contains(&hmac_diharapkan(&nik, 1)));
}

#[tokio::test]
#[ignore]
async fn permintaan_dengan_nik_tanpa_manifest_tetap_menyimpan_larik_kosong_bukan_null() {
    let u = siapkan().await;
    let (uid, c) = u.auditor().await;
    let p = u.provider().await;
    let nik = nik_sintetis();
    let (st, j) = u
        .json(
            Method::POST,
            RESTORE,
            &c,
            Some(badan(p, tanggal(130), tanggal(129), Some(&nik))),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let id: Uuid = j["restore_id"].as_str().unwrap().parse().unwrap();
    // NULL means "no NIK" to the range trigger: it would turn a targeted restore into a full one
    let (jenis, panjang): (String, i32) = sqlx::query_as(
        "SELECT jsonb_typeof(nik_hmac_per_versi), jsonb_array_length(nik_hmac_per_versi) FROM arsip_restore_permintaan WHERE restore_id = $1",
    )
    .bind(id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!((jenis.as_str(), panjang), ("array", 0));
    assert_eq!(u.jumlah_permintaan(uid).await, 1);
}

#[tokio::test]
#[ignore]
async fn permintaan_tanpa_nik_tidak_membawa_hmac_dan_tidak_menulis_nik_di_audit() {
    let u = siapkan().await;
    let (uid, c) = u.auditor().await;
    let p = u.provider().await;
    let (st, j) = u
        .json(
            Method::POST,
            RESTORE,
            &c,
            Some(badan(p, tanggal(130), tanggal(124), None)),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "tujuh hari tepat boleh");
    let id: Uuid = j["restore_id"].as_str().unwrap().parse().unwrap();
    let (hmac, tersamar): (Option<Value>, Option<String>) = sqlx::query_as(
        "SELECT nik_hmac_per_versi, nik_tersamar::text FROM arsip_restore_permintaan WHERE restore_id = $1",
    )
    .bind(id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert!(hmac.is_none() && tersamar.is_none());
    let (nik_hmac_a, tampil): (Option<String>, String) =
        sqlx::query_as("SELECT nik_hmac, tampilan_nik FROM audit_akses WHERE pengguna_id = $1 AND aksi = 'minta_restore'")
            .bind(uid)
            .fetch_one(&u.su)
            .await
            .unwrap();
    assert!(nik_hmac_a.is_none());
    assert_eq!(tampil, "tidak_ada");
}

#[tokio::test]
#[ignore]
async fn rentang_divalidasi_di_handler_dengan_galat_field_dan_tanpa_baris_atau_audit() {
    let u = siapkan().await;
    let (uid, c) = u.auditor().await;
    let p = u.provider().await;
    let nik = nik_sintetis();
    let dari = tanggal(400);

    let kasus: Vec<(&str, Value, &str, &str, Option<f64>)> = vec![
        (
            "dengan NIK 12 bulan + 1 hari",
            badan(
                p,
                dari,
                dari + chrono::Months::new(12) + Duration::days(1),
                Some(&nik),
            ),
            "sampai",
            "range_too_long",
            Some(12.0),
        ),
        (
            "tanpa NIK 8 hari",
            badan(p, dari, dari + Duration::days(7), None),
            "sampai",
            "range_too_long",
            Some(7.0),
        ),
        (
            "sampai sebelum dari",
            badan(p, dari, dari - Duration::days(1), None),
            "sampai",
            "out_of_range",
            None,
        ),
        (
            "NIK bukan 16 digit",
            badan(p, dari, dari, Some("31750000")),
            "nik",
            "string_pattern_mismatch",
            Some(16.0),
        ),
        (
            "alasan pendek",
            {
                let mut b = badan(p, dari, dari, None);
                b["alasan"] = json!("pendek");
                b
            },
            "alasan",
            "out_of_range",
            Some(500.0),
        ),
    ];
    for (nama, b, field, kode, batas) in kasus {
        let (st, j) = u.json(Method::POST, RESTORE, &c, Some(b)).await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{nama}: {j}");
        assert_eq!(kode_masalah(&j), Some("validation_error"), "{nama}");
        let e = j["errors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| jalur(e) == field)
            .unwrap_or_else(|| panic!("{nama}: tidak ada galat {field}: {j}"));
        assert_eq!(e["type"], kode, "{nama}");
        assert_eq!(e["ctx"]["limit"].as_f64(), batas, "{nama}");
        assert!(
            !j.to_string().contains(&nik),
            "{nama}: galat tidak menggemakan NIK"
        );
    }
    // field tak dikenal dan badan bukan objek: 422, tanpa efek
    let mut b = badan(p, dari, dari, None);
    b["nik_hmac"] = json!("x");
    let (st, _) = u.json(Method::POST, RESTORE, &c, Some(b)).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        u.jumlah_permintaan(uid).await,
        0,
        "tidak ada baris permintaan"
    );
    assert_eq!(u.jumlah_minta_audit(uid).await, 0, "tidak ada baris audit");

    // exactly the limits: 12 months with a NIK, 7 days without
    let (st, _) = u
        .json(
            Method::POST,
            RESTORE,
            &c,
            Some(badan(p, dari, dari + chrono::Months::new(12), Some(&nik))),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "tepat 12 bulan dengan NIK");
    let (st, _) = u
        .json(
            Method::POST,
            RESTORE,
            &c,
            Some(badan(p, dari, dari + Duration::days(6), None)),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "tepat 7 hari tanpa NIK");
    assert_eq!(u.jumlah_permintaan(uid).await, 2);
}

#[tokio::test]
#[ignore]
async fn batas_rentang_mengikuti_pengaturan_platform() {
    let u = siapkan().await;
    let (_, c) = u.auditor().await;
    let p = u.provider().await;
    let dari = tanggal(400);
    sqlx::query("INSERT INTO konfigurasi_platform (kunci, nilai) VALUES ('restore_rentang_tanpa_nik_maks_hari', '3'::jsonb) ON CONFLICT (kunci) DO UPDATE SET nilai = '3'::jsonb")
        .execute(&u.su)
        .await
        .unwrap();
    let (st, j) = u
        .json(
            Method::POST,
            RESTORE,
            &c,
            Some(badan(p, dari, dari + Duration::days(3), None)),
        )
        .await;
    // restore the default before asserting, the database is shared
    sqlx::query("UPDATE konfigurasi_platform SET nilai = '7'::jsonb WHERE kunci = 'restore_rentang_tanpa_nik_maks_hari'")
        .execute(&u.su)
        .await
        .unwrap();
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{j}");
    assert_eq!(j["errors"][0]["ctx"]["limit"].as_f64(), Some(3.0));
}

#[tokio::test]
#[ignore]
async fn provider_tidak_dikenal_404_dan_kunci_versi_hilang_409_tanpa_efek() {
    let u = siapkan().await;
    let (uid, c) = u.auditor().await;
    let (st, j) = u
        .json(
            Method::POST,
            RESTORE,
            &c,
            Some(badan(Uuid::now_v7(), tanggal(130), tanggal(129), None)),
        )
        .await;
    assert_eq!(
        (st, kode_masalah(&j)),
        (StatusCode::NOT_FOUND, Some("not_found"))
    );

    // an object of the range was hashed with key version 2, which this server does not hold
    let p = u.provider().await;
    u.manifest(p, tanggal(130), 2).await;
    let nik = nik_sintetis();
    let (st, j) = u
        .json(
            Method::POST,
            RESTORE,
            &c,
            Some(badan(p, tanggal(131), tanggal(129), Some(&nik))),
        )
        .await;
    assert_eq!(
        (st, kode_masalah(&j)),
        (StatusCode::CONFLICT, Some("hmac_key_unavailable"))
    );
    assert!(!j.to_string().contains(&nik));
    assert_eq!(u.jumlah_permintaan(uid).await, 0);
    assert_eq!(u.jumlah_minta_audit(uid).await, 0);
    // without a NIK the key version does not matter: everything in range is restored
    let (st, _) = u
        .json(
            Method::POST,
            RESTORE,
            &c,
            Some(badan(p, tanggal(131), tanggal(129), None)),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
}

#[tokio::test]
#[ignore]
async fn tanpa_kunci_nik_operasi_nik_menjawab_503_bukan_digest_polos() {
    let u = siapkan_dengan(false).await;
    let (uid, c) = u.auditor().await;
    let p = u.provider().await;
    let (st, j) = u
        .json(
            Method::POST,
            RESTORE,
            &c,
            Some(badan(p, tanggal(130), tanggal(129), None)),
        )
        .await;
    assert_eq!(
        (st, kode_masalah(&j)),
        (StatusCode::SERVICE_UNAVAILABLE, Some("service_unavailable"))
    );
    assert_eq!(u.jumlah_permintaan(uid).await, 0);
}

// ---------------------------------------------------------------------------
// listArsipRestore
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore]
async fn daftar_hanya_milik_pemanggil_dengan_nik_tersamar_dan_tanpa_hmac() {
    let u = siapkan().await;
    let (_, c1) = u.auditor().await;
    let (_, c2) = u.auditor().await;
    let p = u.provider().await;
    u.manifest(p, tanggal(130), 1).await;
    let nik = nik_sintetis();
    let (_, a) = u
        .json(
            Method::POST,
            RESTORE,
            &c1,
            Some(badan(p, tanggal(131), tanggal(129), Some(&nik))),
        )
        .await;
    let (_, b) = u
        .json(
            Method::POST,
            RESTORE,
            &c1,
            Some(badan(p, tanggal(131), tanggal(129), None)),
        )
        .await;
    let (_, lain) = u
        .json(
            Method::POST,
            RESTORE,
            &c2,
            Some(badan(p, tanggal(131), tanggal(129), None)),
        )
        .await;

    let (st, j) = u.json(Method::GET, RESTORE, &c1, None).await;
    assert_eq!(st, StatusCode::OK);
    let baris = j["baris"].as_array().unwrap();
    let ids: Vec<&str> = baris
        .iter()
        .map(|r| r["restore_id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids.len(),
        2,
        "hanya dua permintaan milik pemanggil: {ids:?}"
    );
    assert!(
        ids.contains(&a["restore_id"].as_str().unwrap())
            && ids.contains(&b["restore_id"].as_str().unwrap())
    );
    assert!(
        !ids.contains(&lain["restore_id"].as_str().unwrap()),
        "permintaan auditor lain tidak pernah muncul"
    );
    // newest first
    assert_eq!(ids[0], b["restore_id"].as_str().unwrap());
    let dengan_nik = baris
        .iter()
        .find(|r| r["restore_id"] == a["restore_id"])
        .unwrap();
    assert_eq!(
        dengan_nik["nik_tersamar"],
        format!("************{}", &nik[12..])
    );
    assert_eq!(dengan_nik["status"], "antre");
    assert_eq!(dengan_nik["provider_id"], p.to_string());
    for r in baris {
        let obj = r.as_object().unwrap();
        for terlarang in [
            "nik",
            "nik_hmac",
            "nik_hmac_per_versi",
            "alasan",
            "diminta_oleh",
            "audit_id",
        ] {
            assert!(
                !obj.contains_key(terlarang),
                "daftar tidak boleh memuat {terlarang}"
            );
        }
    }
    let tanpa_nik = baris
        .iter()
        .find(|r| r["restore_id"] == b["restore_id"])
        .unwrap();
    assert!(
        tanpa_nik.get("nik_tersamar").is_none(),
        "restore penuh tidak punya NIK tersamar"
    );

    // status filter, and a bad one is a field error
    let (st, j) = u
        .json(Method::GET, &format!("{RESTORE}?status=siap"), &c1, None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(j["baris"].as_array().unwrap().is_empty());
    let (st, j) = u
        .json(Method::GET, &format!("{RESTORE}?status=antre"), &c1, None)
        .await;
    assert_eq!(
        (st, j["baris"].as_array().unwrap().len()),
        (StatusCode::OK, 2)
    );
    let (st, j) = u
        .json(Method::GET, &format!("{RESTORE}?status=hilang"), &c1, None)
        .await;
    assert_eq!(
        (st, kode_masalah(&j)),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("validation_error"))
    );
    let (st, j) = u
        .json(Method::GET, &format!("{RESTORE}?kursor=rusak"), &c1, None)
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j["errors"][0]["loc"], json!(["kursor"]));
}

#[tokio::test]
#[ignore]
async fn daftar_berhalaman_dengan_kursor_urutan_total_tanpa_tumpang_tindih() {
    let u = siapkan().await;
    let (uid, c) = u.auditor().await;
    let p = u.provider().await;
    // 52 requests with one and the same diminta_at: only (diminta_at, restore_id) gives a total order. They are `gagal`:
    // an auditor may have at most 5 that are antre, berjalan or siap (tg_restore_batas_aktif), and these are only for paging.
    let mut tx = u.su.begin().await.unwrap();
    let mut semua = Vec::new();
    for _ in 0..52 {
        let rid = Uuid::now_v7();
        let aid = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, hasil, sumber_ip, sesi_id, alasan, target_restore_id, sumber, filter_kueri)
             VALUES ($1, $2, 'auditor', 'minta_restore', 'tidak_ada', 'diizinkan', '10.0.0.9', 'sesi-uji', $3, $4, 'online', '{}')",
        )
        .bind(aid)
        .bind(uid)
        .bind(ALASAN)
        .bind(rid)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO arsip_restore_permintaan (restore_id, diminta_oleh, audit_id, provider_id, rentang_mulai, rentang_selesai, alasan, status, diminta_at)
             VALUES ($1, $2, $3, $4, '2026-01-01', '2026-01-02', $5, 'gagal', '2026-11-01T00:00:00Z')",
        )
        .bind(rid)
        .bind(uid)
        .bind(aid)
        .bind(p)
        .bind(ALASAN)
        .execute(&mut *tx)
        .await
        .unwrap();
        semua.push(rid.to_string());
    }
    tx.commit().await.unwrap();

    let (st, j1) = u.json(Method::GET, RESTORE, &c, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j1["baris"].as_array().unwrap().len(), 50);
    let kursor = j1["kursor"]
        .as_str()
        .expect("ada halaman berikutnya")
        .to_owned();
    let (st, j2) = u
        .json(Method::GET, &format!("{RESTORE}?kursor={kursor}"), &c, None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j2["baris"].as_array().unwrap().len(), 2);
    assert!(j2.get("kursor").is_none(), "halaman terakhir tanpa kursor");
    let mut dilihat: Vec<String> = j1["baris"]
        .as_array()
        .unwrap()
        .iter()
        .chain(j2["baris"].as_array().unwrap())
        .map(|r| r["restore_id"].as_str().unwrap().to_owned())
        .collect();
    dilihat.sort();
    semua.sort();
    assert_eq!(dilihat, semua, "semua permintaan muncul tepat sekali");
}

// ---------------------------------------------------------------------------
// S7: batas restore aktif per auditor, S5: sidik kunci NIK, daftar provider
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore]
async fn batas_restore_aktif_409_dan_permintaan_serentak_tidak_melewatinya() {
    let u = siapkan().await;
    let p = u.provider().await;
    let (uid, c) = u.auditor().await;
    let kirim = |c: String, hari: i64| {
        let u = &u;
        async move {
            u.json(
                Method::POST,
                RESTORE,
                &c,
                Some(badan(p, tanggal(hari + 1), tanggal(hari), None)),
            )
            .await
        }
    };
    for hari in 130..135 {
        let (st, _) = kirim(c.clone(), hari).await;
        assert_eq!(st, StatusCode::ACCEPTED, "permintaan {hari}");
    }
    let (st, j) = kirim(c.clone(), 140).await;
    assert_eq!(
        (st, kode_masalah(&j)),
        (StatusCode::CONFLICT, Some("active_restore_limit_reached")),
        "permintaan keenam"
    );
    assert_eq!(
        u.jumlah_permintaan(uid).await,
        5,
        "tidak ada baris tambahan"
    );
    assert_eq!(
        u.jumlah_minta_audit(uid).await,
        5,
        "permintaan yang ditolak tidak meninggalkan baris audit minta_restore"
    );
    assert!(
        !j.to_string().contains(&uid.to_string()),
        "jawaban tidak memuat id pengguna"
    );

    // a failed or expired request frees a slot
    sqlx::query(
        "UPDATE arsip_restore_permintaan SET status = 'gagal', error_terakhir = 'basis_data'
          WHERE restore_id = (SELECT restore_id FROM arsip_restore_permintaan WHERE diminta_oleh = $1 ORDER BY diminta_at LIMIT 1)",
    )
    .bind(uid)
    .execute(&u.su)
    .await
    .unwrap();
    let (st, _) = kirim(c.clone(), 141).await;
    assert_eq!(st, StatusCode::ACCEPTED, "satu slot kosong");

    // another auditor is not affected
    let (uid2, c2) = u.auditor().await;
    let (st, _) = kirim(c2.clone(), 130).await;
    assert_eq!(st, StatusCode::ACCEPTED);
    assert_eq!(u.jumlah_permintaan(uid2).await, 1);

    // concurrent requests at the cap minus one: exactly one gets in (the count and the insert are serialised per auditor)
    let (uid3, c3) = u.auditor().await;
    for hari in 130..134 {
        let (st, _) = kirim(c3.clone(), hari).await;
        assert_eq!(st, StatusCode::ACCEPTED);
    }
    let (a, b, d) = tokio::join!(
        kirim(c3.clone(), 150),
        kirim(c3.clone(), 151),
        kirim(c3.clone(), 152)
    );
    let hasil = [a.0, b.0, d.0];
    assert_eq!(
        hasil.iter().filter(|s| **s == StatusCode::ACCEPTED).count(),
        1,
        "tepat satu yang lolos: {hasil:?}"
    );
    assert_eq!(
        hasil.iter().filter(|s| **s == StatusCode::CONFLICT).count(),
        2,
        "{hasil:?}"
    );
    assert_eq!(u.jumlah_permintaan(uid3).await, 5);
}

#[tokio::test]
#[ignore]
async fn sidik_kunci_nik_dicatat_sebagai_pr_admin_api_dan_kunci_lain_ditolak() {
    use poolrouter_core::arsip::VersiKunciHmac;
    use poolrouter_core::nik_hmac::{GalatSidik, pastikan_sidik};
    let u = siapkan().await;
    // version 78: used by this test only (the table is append-only)
    let versi = VersiKunciHmac::baru(78).unwrap();
    let kunci = KunciNikHmac::dari_bytes(versi, &[0x33; 40]).unwrap();
    pastikan_sidik(&u.pool, &kunci).await.expect("daftar");
    pastikan_sidik(&u.pool, &kunci).await.expect("sama");
    let lain = KunciNikHmac::dari_bytes(versi, &[0x44; 40]).unwrap();
    let e = pastikan_sidik(&u.pool, &lain)
        .await
        .expect_err("kunci lain");
    assert!(matches!(e, GalatSidik::Beda(78)), "{e}");
}

#[tokio::test]
#[ignore]
async fn daftar_provider_auditor_hanya_id_dan_nama_tanpa_step_up_dan_hanya_auditor() {
    let u = siapkan().await;
    let p1 = u.provider().await;
    let p2 = u.provider().await;
    // an auditor with TOTP and a stale session: no step-up for this read
    let (uid, c) = u.pengguna("auditor", false).await;
    sqlx::query(
        "INSERT INTO pengguna_mfa (pengguna_id, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, status, dikonfirmasi_at)
         VALUES ($1, '\\xaa', '\\xbb', '\\xcc', 'kek-uji', 'aktif', now())",
    )
    .bind(uid)
    .execute(&u.su)
    .await
    .unwrap();
    let (st, j) = u
        .json(Method::GET, "/admin/v1/auditor/providers", &c, None)
        .await;
    assert_eq!(st, StatusCode::OK, "{j}");
    let baris = j["baris"].as_array().unwrap();
    for id in [p1, p2] {
        let b = baris
            .iter()
            .find(|b| b["provider_id"] == id.to_string())
            .unwrap_or_else(|| panic!("provider {id} tidak ada di daftar"));
        let kunci: std::collections::BTreeSet<&str> =
            b.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            kunci,
            ["nama", "provider_id"].into_iter().collect(),
            "hanya id dan nama"
        );
    }
    // ordered by name in the database's own collation (the same `ORDER BY nama, provider_id` the handler runs)
    let nama: Vec<String> = baris
        .iter()
        .filter_map(|b| b["nama"].as_str().map(str::to_owned))
        .collect();
    let urut: Vec<String> =
        sqlx::query_scalar("SELECT nama FROM provider ORDER BY nama, provider_id")
            .fetch_all(&u.su)
            .await
            .unwrap();
    assert_eq!(nama, urut, "urut nama");

    // another role is refused, and the refusal is audited like every auditor operation
    let (uid_op, c_op) = u.pengguna("operator", true).await;
    let (st, j) = u
        .json(Method::GET, "/admin/v1/auditor/providers", &c_op, None)
        .await;
    assert_eq!(
        (st, kode_masalah(&j)),
        (StatusCode::FORBIDDEN, Some("forbidden"))
    );
    assert_eq!(u.jumlah_ditolak(uid_op).await, 1);
    let (st, _, _) = u
        .kirim_dari(Method::GET, "/admin/v1/auditor/providers", None, ASAL, None)
        .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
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
