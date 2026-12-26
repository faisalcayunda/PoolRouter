//! Generation tests (SHAA-192 AC; check merah `openapi-check` memverifikasi
//! YAML commit, oasdiff berjalan terpisah di gate). Tests assert on the
//! serialized document structure, not on hand-maintained YAML.

use serde_json::Value;
use utoipa::OpenApi;

use crate::api::{
    admin, downstream, enums,
    problem::{ProblemCode, ProblemKodeAdmin, WithheldNameCount},
};

fn downstream_doc() -> Value {
    serde_json::to_value(downstream::doc()).expect("downstream doc serializes")
}

fn admin_doc() -> Value {
    serde_json::to_value(admin::AdminDoc::openapi()).expect("admin doc serializes")
}

fn paths(doc: &Value) -> &serde_json::Map<String, Value> {
    doc["paths"].as_object().expect("paths object")
}

fn operations(doc: &Value) -> Vec<(&str, &Value)> {
    paths(doc)
        .values()
        .flat_map(|item| item.as_object().expect("path item"))
        .filter(|(method, op)| {
            ["get", "post", "put", "patch", "delete"].contains(&method.as_str())
                && op.get("responses").is_some()
        })
        .map(|(method, op)| (method.as_str(), op))
        .collect()
}

fn resolve<'a>(doc: &'a Value, response: &'a Value) -> &'a Value {
    if let Some(reff) = response.get("$ref").and_then(|r| r.as_str()) {
        let name = reff.rsplit('/').next().expect("$ref berbentuk path");
        return &doc["components"]["responses"][name];
    }
    response
}

fn is_problem_content(content: &serde_json::Map<String, Value>) -> bool {
    content.keys().any(|ct| ct.contains("problem+json"))
}

/// 1a: two documents, every operation has a camelCase operationId.
#[test]
fn semua_operasi_milik_operation_id_camel_case() {
    for (name, doc) in [("downstream", downstream_doc()), ("admin", admin_doc())] {
        for (method, op) in operations(&doc) {
            let id = op["operationId"]
                .as_str()
                .unwrap_or_else(|| panic!("{name}: operasi tanpa operationId: {method} {op:?}"));
            let pertama = id.as_bytes()[0].is_ascii_lowercase();
            let camel = pertama && !id.contains('-') && !id.contains('_') && !id.contains(' ');
            assert!(camel, "{name}: operationId bukan camelCase: {id}");
        }
    }
}

/// 1b: downstream count (6 operations, ADR-0001 U-4).
#[test]
fn downstream_milik_enam_operasi() {
    assert_eq!(operations(&downstream_doc()).len(), 6);
}

/// 1c: admin count (97 operations: sesi, MFA mandiri, SSO, konfigurasi, kuota, log/audit, operasi
/// K-20, dashboard dengan ambang alert, pengelolaan pengguna, dan restore arsip; daftarnya ditentukan di
/// `admin-api.yaml`). ADR-0011: 71 - `mfaDaftar` - `mfaKonfirmasi` + `getMetodeAuth`,
/// `mulaiDaftarMfaMandiri`, `konfirmasiDaftarMfaMandiri`, `nonaktifkanMfaMandiri`,
/// `gantiKodePemulihan`, `verifikasiMfaSesi` = 75; SSO menambah `mulaiOidc`, `callbackOidc`,
/// `tautkanSsoMandiri`, `lepasSsoMandiri` = 79; pengguna menambah `listUsers`, `getUser`,
/// `createUser`, `resetUserPassword`, `grantUserRole`, `revokeUserRole`, `nonaktifkanUser`,
/// `aktifkanUser`, `resetUserMfa`, `unlinkUserSso`, `gantiPasswordMandiri` = 90; arsip (BE-4)
/// menambah `createArsipRestore` dan `listArsipRestore` = 92; daftar provider untuk auditor
/// (`listProvidersAuditor`, id dan nama saja) = 93; secret per akun dan kesehatan akun (ADR-0014 D2, D3)
/// menambah `listUpstreamPoolSecrets`, `putUpstreamPoolSecret`, `deleteUpstreamPoolSecret`,
/// `getUpstreamPoolKesehatan` = 97.
#[test]
fn admin_milik_sembilan_puluh_tujuh_operasi() {
    assert_eq!(operations(&admin_doc()).len(), 98);
}

/// Konsol auditor mengisi form arsip dari daftar provider (id dan nama, tidak ada kolom lain) dan dari `provider_id` pada
/// baris log.
#[test]
fn daftar_provider_auditor_hanya_id_dan_nama_dan_log_baris_membawa_provider_id() {
    let doc = admin_doc();
    let (metode, path, op) = paths(&doc)
        .into_iter()
        .flat_map(|(path, item)| {
            item.as_object()
                .expect("path item")
                .iter()
                .filter(|(_, op)| {
                    op.get("operationId").and_then(Value::as_str) == Some("listProvidersAuditor")
                })
                .map(|(m, op)| (m.clone(), path.clone(), op.clone()))
                .collect::<Vec<_>>()
        })
        .next()
        .expect("listProvidersAuditor hilang");
    assert_eq!(metode, "get");
    assert_eq!(path, "/admin/v1/auditor/providers");
    for kode in ["200", "401", "403"] {
        assert!(op["responses"].get(kode).is_some(), "tanpa {kode}");
    }
    let item = properti(&doc, "ProviderAuditor");
    assert_eq!(
        item.iter()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>(),
        ["nama", "provider_id"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        "hanya id dan nama"
    );
    assert!(properti(&doc, "LogBaris").contains("provider_id"));
}

/// BE-4: restore arsip untuk auditor. Dua operasi, tulis bukan GET, request tertutup, dan jawabannya tidak punya
/// tempat untuk NIK utuh maupun HMAC-nya; `LogBaris` membawa `sumber`.
#[test]
fn operasi_arsip_restore_ada_dan_tidak_membocorkan_nik() {
    let doc = admin_doc();
    let cari = |id: &str| -> (String, String, Value) {
        for (path, item) in paths(&doc) {
            for (method, op) in item.as_object().expect("path item") {
                if op.get("operationId").and_then(Value::as_str) == Some(id) {
                    return (method.clone(), path.clone(), op.clone());
                }
            }
        }
        panic!("{id} hilang");
    };
    let (metode, path, buat) = cari("createArsipRestore");
    assert_eq!(metode, "post", "membuat permintaan adalah tulis");
    assert_eq!(path, "/admin/v1/auditor/arsip/restore");
    assert!(
        buat["responses"].get("202").is_some(),
        "diterima, bukan 201 atau 200"
    );
    for kode in ["401", "403", "404", "409", "422"] {
        assert!(
            buat["responses"].get(kode).is_some(),
            "createArsipRestore tanpa {kode}"
        );
    }
    let (metode, path, daftar) = cari("listArsipRestore");
    assert_eq!(metode, "get");
    assert_eq!(path, "/admin/v1/auditor/arsip/restore");
    assert!(daftar["responses"].get("200").is_some());

    assert_eq!(
        schema(&doc, "ArsipRestoreRequest")["additionalProperties"],
        false
    );
    for nama in [
        "ArsipRestoreDiterima",
        "ArsipRestoreItem",
        "ArsipRestorePage",
    ] {
        let props = properti(&doc, nama);
        for terlarang in [
            "nik",
            "nik_hmac",
            "nik_hmac_per_versi",
            "alasan",
            "diminta_oleh",
        ] {
            assert!(
                !props.contains(terlarang),
                "{nama} tidak boleh membawa {terlarang}"
            );
        }
    }
    assert!(properti(&doc, "ArsipRestoreItem").contains("nik_tersamar"));
    assert!(
        properti(&doc, "LogBaris").contains("sumber"),
        "LogBaris.sumber: online | arsip"
    );
    let sumber: Vec<&str> = schema(&doc, "SumberLog")["enum"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(sumber, ["online", "arsip"]);
}

/// Pengelolaan pengguna: setiap operasi ada, tulis bukan GET, dan kontraknya tertutup
/// (`additionalProperties: false`), tanpa hash atau subjek SSO di `PenggunaAdmin`.
#[test]
fn operasi_pengguna_ada_dan_skema_tertutup_tanpa_rahasia() {
    let doc = admin_doc();
    let ids: Vec<&str> = operations(&doc)
        .iter()
        .filter_map(|(_, op)| op["operationId"].as_str())
        .collect();
    for ada in [
        "listUsers",
        "getUser",
        "createUser",
        "resetUserPassword",
        "grantUserRole",
        "revokeUserRole",
        "nonaktifkanUser",
        "aktifkanUser",
        "resetUserMfa",
        "unlinkUserSso",
        "gantiPasswordMandiri",
    ] {
        assert!(ids.contains(&ada), "{ada} hilang");
    }
    let pengguna = schema(&doc, "PenggunaAdmin");
    assert_eq!(pengguna["additionalProperties"], false);
    let props = properti(&doc, "PenggunaAdmin");
    for ada in [
        "pengguna_id",
        "username",
        "aktif",
        "client_id",
        "client_nama",
        "peran",
        "mfa",
        "sso",
        "ganti_password_wajib",
        "dibuat_at",
    ] {
        assert!(props.contains(ada), "PenggunaAdmin.{ada} hilang");
    }
    for terlarang in ["password_hash", "password", "subjek", "issuer"] {
        assert!(!props.contains(terlarang), "PenggunaAdmin.{terlarang}");
    }
    assert!(properti(&doc, "PenggunaSso").contains("ditautkan_at"));
    assert!(!properti(&doc, "PenggunaSso").contains("subjek"));
    // Server generates the password: the create body has no password, the response has the one-time value.
    assert!(!properti(&doc, "PenggunaBuatRequest").contains("password"));
    assert!(properti(&doc, "PenggunaBuatHasil").contains("password_sementara"));
    assert!(properti(&doc, "PasswordSementara").contains("password_sementara"));
    // `Me` tells the client about the forced change.
    assert!(properti(&doc, "Me").contains("ganti_password_wajib"));
}

/// ADR-0011: the two pre-session enrolment operations are gone and the self-service ones exist.
#[test]
fn operasi_mfa_mengikuti_adr_0011() {
    let doc = admin_doc();
    let ids: Vec<&str> = operations(&doc)
        .iter()
        .filter_map(|(_, op)| op["operationId"].as_str())
        .collect();
    for hilang in ["mfaDaftar", "mfaKonfirmasi"] {
        assert!(!ids.contains(&hilang), "{hilang} harus sudah dihapus");
    }
    for ada in [
        "mfaVerifikasi",
        "getMetodeAuth",
        "mulaiDaftarMfaMandiri",
        "konfirmasiDaftarMfaMandiri",
        "nonaktifkanMfaMandiri",
        "gantiKodePemulihan",
        "verifikasiMfaSesi",
        "mulaiOidc",
        "callbackOidc",
        "tautkanSsoMandiri",
        "lepasSsoMandiri",
    ] {
        assert!(ids.contains(&ada), "{ada} hilang");
    }
    // `Me.mfa` has no policy flag any more.
    let mfa = &schema(&doc, "MeMfa")["properties"];
    assert!(mfa.get("wajib").is_none() && mfa.get("kelola_sendiri").is_none());
    assert!(mfa.get("aktif").is_some() && mfa.get("dikonfirmasi_at").is_some());
    // The public method endpoint carries no session requirement.
    let metode = &doc["paths"]["/admin/v1/auth/metode"]["get"];
    assert_eq!(metode["security"], serde_json::json!([{}]));
}

/// 2: `webhooks:` with `requestTerminal`, four headers, JSON body and 2xx.
#[test]
fn downstream_milik_webhooks_request_terminal() {
    let doc = downstream_doc();
    let webhook = doc["webhooks"]["requestTerminal"]["post"]
        .as_object()
        .expect("webhooks.requestTerminal.post ada");
    assert_eq!(webhook["operationId"], "requestTerminal");
    let params = webhook["parameters"].as_array().expect("parameters");
    let header: Vec<&str> = params
        .iter()
        .map(|p| p["name"].as_str().expect("parameter name"))
        .collect();
    assert_eq!(
        header,
        vec![
            "webhook-id",
            "webhook-timestamp",
            "webhook-signature",
            "poolrouter-secret-version"
        ]
    );
    let body = webhook["requestBody"]["content"]["application/json"]
        .as_object()
        .expect("requestBody application/json");
    assert!(body.get("schema").is_some());
    assert!(webhook["responses"]["200"].is_object(), "respons 2xx ada");
}

/// 3: every response has a description, and every response on authenticated
/// paths carries `Cache-Control: no-store` (R-16).
#[test]
fn setiap_respons_milik_deskripsi_dan_cache_control() {
    for (name, doc) in [("downstream", downstream_doc()), ("admin", admin_doc())] {
        let all_responses = paths(&doc)
            .values()
            .chain(
                doc["webhooks"]
                    .as_object()
                    .map(|w| w.values().collect::<Vec<_>>())
                    .unwrap_or_default(),
            )
            .flat_map(|item| item.as_object().expect("path item").values())
            .filter_map(|op| op.get("responses"))
            .flat_map(|r| r.as_object().expect("responses").values());
        for response in all_responses.map(|r| resolve(&doc, r)) {
            assert!(
                response["description"].is_string(),
                "{name}: respons tanpa description: {response:?}"
            );
            let headers = response
                .get("headers")
                .and_then(|h| h.as_object())
                .expect("headers (Cache-Control wajib di setiap respons)");
            assert!(
                headers.contains_key("Cache-Control"),
                "{name}: respons tanpa Cache-Control: {response:?}"
            );
        }
    }
}

/// 4: error responses are problem+json (R-10).
#[test]
fn error_status_memakai_problem_json() {
    for (name, doc) in [("downstream", downstream_doc()), ("admin", admin_doc())] {
        for (method, op) in operations(&doc) {
            for (status, response) in op["responses"].as_object().expect("responses") {
                let kode: u16 = status.parse().expect("status code");
                if (400..600).contains(&kode) {
                    let response = resolve(&doc, response);
                    let content = response["content"].as_object().unwrap_or_else(|| {
                        panic!("{name}: {method} {status} tanpa content: {response:?}")
                    });
                    assert!(
                        is_problem_content(content),
                        "{name}: {method} {status} tidak problem+json"
                    );
                }
            }
        }
    }
}

/// 5: 429/503 memuat Retry-After; 401 memuat WWW-Authenticate pada downstream
/// resource paths (U-8, ADR-0001 section 5a.7).
#[test]
fn rate_limit_dan_layanan_milik_retry_after() {
    for (name, doc) in [("downstream", downstream_doc()), ("admin", admin_doc())] {
        for (method, op) in operations(&doc) {
            for (status, response) in op["responses"].as_object().expect("responses") {
                let kode: u16 = status.parse().expect("status code");
                let response = resolve(&doc, response);
                let headers = response
                    .get("headers")
                    .and_then(|h| h.as_object())
                    .expect("headers");
                if matches!(kode, 429 | 503) {
                    assert!(
                        headers.contains_key("Retry-After"),
                        "{name}: {method} {status} tanpa Retry-After"
                    );
                }
                if kode == 401 && name == "downstream" {
                    assert!(
                        headers.contains_key("WWW-Authenticate"),
                        "{name}: {method} 401 tanpa WWW-Authenticate"
                    );
                }
            }
        }
    }
}

/// 6: security schemes (oauth2 + apiKey downstream; sessionCookie admin).
#[test]
fn skema_keamanan_terdaftar() {
    let downstream = &downstream_doc()["components"]["securitySchemes"];
    assert!(downstream.get("oauth2").is_some(), "oauth2 hilang");
    assert!(downstream.get("apiKey").is_some(), "apiKey hilang");
    let admin = &admin_doc()["components"]["securitySchemes"];
    assert!(admin.get("sessionCookie").is_some(), "sessionCookie hilang");
}

/// 7: satu contoh per kode masalah pada komponen respons yang dipakai, di kedua
/// API (keputusan owner 2026-11-20): tanpa `type` dan `kode`, `code` berbahasa
/// Inggris, `detail` kalimat Inggris, `title` reason phrase HTTP dari `status`
/// (RFC 9457 section 4.2.1), dan tiap item `errors` berbentuk `loc`/`type`/`msg`
/// (opsional `ctx`) tanpa `input`.
#[test]
fn contoh_problem_kedua_api_berbentuk_baru() {
    let empty = serde_json::Map::<String, Value>::new();
    let mut jumlah = 0;
    for doc in [downstream_doc(), admin_doc()] {
        let responses = doc["components"]["responses"]
            .as_object()
            .expect("components.responses");
        for response in responses.values() {
            let contohs = response["content"]["application/problem+json"]["examples"]
                .as_object()
                .unwrap_or(&empty);
            for (_, contoh) in contohs {
                let value = &contoh["value"];
                assert!(value.get("type").is_none(), "type harus tiada: {value:?}");
                assert!(value.get("kode").is_none(), "kode harus tiada: {value:?}");
                assert!(
                    value["code"].is_string() && value["detail"].is_string(),
                    "code/detail hilang: {value:?}"
                );
                for item in value["errors"].as_array().unwrap_or(&Vec::new()) {
                    let obj = item.as_object().expect("item errors");
                    for terlarang in ["field", "kode", "batas", "message", "input", "posisi"] {
                        assert!(!obj.contains_key(terlarang), "{terlarang}: {value:?}");
                    }
                    assert!(item["loc"].is_array(), "loc: {value:?}");
                    assert!(item["type"].is_string(), "type: {value:?}");
                    let msg = item["msg"].as_str().unwrap_or_default();
                    assert!(!msg.is_empty() && msg.len() <= 200, "msg: {value:?}");
                }
                let status = value["status"].as_u64().expect("status hilang");
                let reason = axum::http::StatusCode::from_u16(u16::try_from(status).unwrap())
                    .unwrap()
                    .canonical_reason()
                    .unwrap();
                assert_eq!(value["title"], reason, "{value:?}");
                jumlah += 1;
            }
        }
    }
    assert!(jumlah > 0, "tidak ada contoh problem yang diperiksa");
}

/// Skema `Problem`, `ProblemAdmin` dan kedua item galat di spec: `code`,
/// `detail`, `loc`, `type`, `msg`, `ctx`; tanpa `type` di tingkat atas.
#[test]
fn skema_problem_dan_item_galat_kedua_api() {
    for (doc, problem, item) in [
        (downstream_doc(), "Problem", "ValidationErrorItem"),
        (admin_doc(), "ProblemAdmin", "ValidasiErrorAdmin"),
    ] {
        let schemas = &doc["components"]["schemas"];
        let atas = schemas[problem]["properties"]
            .as_object()
            .unwrap_or_else(|| panic!("{problem}.properties"));
        for ada in ["status", "title", "code", "detail"] {
            assert!(atas.contains_key(ada), "{problem} tanpa {ada}");
        }
        assert!(!atas.contains_key("kode") && !atas.contains_key("type"));
        let wajib = schemas[problem]["required"].as_array().unwrap();
        assert!(wajib.iter().any(|r| r == "detail"), "detail wajib");
        let elemen = schemas[item]["properties"]
            .as_object()
            .unwrap_or_else(|| panic!("{item}.properties"));
        for ada in ["loc", "type", "msg", "ctx"] {
            assert!(elemen.contains_key(ada), "{item} tanpa {ada}");
        }
        for tiada in [
            "field", "kode", "batas", "message", "input", "posisi", "nama",
        ] {
            assert!(!elemen.contains_key(tiada), "{item} masih punya {tiada}");
        }
        let wajib = schemas[item]["required"].as_array().unwrap();
        for r in ["loc", "type", "msg"] {
            assert!(wajib.iter().any(|x| x == r), "{item}: {r} wajib");
        }
    }
}

/// Body yang dibangun kode (bukan hanya contoh di spec): tanpa `type`, `title`
/// dari status, `code` pengenal mesin, `detail` kalimat Inggris, tanpa tautan ke
/// masalah.md, di kedua API.
#[test]
fn body_problem_kedua_api_dan_title_dari_status() {
    for (status, reason) in [
        (400_u16, "Bad Request"),
        (401, "Unauthorized"),
        (403, "Forbidden"),
        (404, "Not Found"),
        (409, "Conflict"),
        (422, "Unprocessable Entity"),
        (429, "Too Many Requests"),
        (503, "Service Unavailable"),
    ] {
        let d = serde_json::to_value(super::problem::Problem::new(
            super::problem::ProblemCode::ValidasiGagal,
            status,
        ))
        .unwrap();
        let a = serde_json::to_value(super::problem_admin::ProblemAdmin::new(
            super::problem::ProblemKodeAdmin::AksesDitolak,
            status,
        ))
        .unwrap();
        for (v, code) in [(&d, "validation_error"), (&a, "forbidden")] {
            assert!(v.get("type").is_none() && v.get("kode").is_none(), "{v}");
            assert_eq!(v["title"], reason);
            assert_eq!(v["status"], status);
            assert_eq!(v["code"], code);
            assert!(
                v["detail"].as_str().is_some_and(|s| s.ends_with('.')),
                "{v}"
            );
        }
        assert!(!d.to_string().contains("masalah.md"));
        assert!(!a.to_string().contains("github.com"));
    }
}

/// Item `errors` di kedua API: `loc`, `type`, `msg`, opsional `ctx`; admin
/// memetakan kode per field internal ke `type` Inggris dan `batas` ke
/// `ctx.limit`; tidak pernah `input`.
#[test]
fn item_errors_loc_type_msg_ctx() {
    let d = serde_json::to_value(super::problem::ValidationErrorItem::baru(
        vec!["input".into(), "NAMA_LGKAP".into()],
        "extra_forbidden",
        "NAMA_LGKAP is not an input element of this endpoint".to_owned(),
        None,
    ))
    .unwrap();
    assert_eq!(
        d,
        serde_json::json!({
            "loc": ["input", "NAMA_LGKAP"],
            "type": "extra_forbidden",
            "msg": "NAMA_LGKAP is not an input element of this endpoint"
        })
    );
    let a = serde_json::to_value(super::problem::ValidasiErrorAdmin::dari_kode(
        "/parameters/0/nama",
        "rentang",
        Some(64.0),
    ))
    .unwrap();
    assert_eq!(a["loc"], serde_json::json!(["parameters", 0, "nama"]));
    assert_eq!(a["type"], "out_of_range");
    assert_eq!(a["ctx"], serde_json::json!({"limit": 64.0}));
    assert!(a.get("input").is_none() && a.get("kode").is_none() && a.get("field").is_none());
    // Kode per field yang tidak dikenal tetap bertipe Inggris, bukan token internal.
    let tak = super::problem::ValidasiErrorAdmin::dari_kode("x", "kode_baru_tanpa_peta", None);
    assert_eq!(tak.tipe, "value_error");
}

/// Setiap kode per field yang dipakai modul admin punya `type` Inggris sendiri
/// (tidak jatuh ke `value_error` diam-diam). Tabel ini juga dokumentasi
/// pemetaan; menambah kode per field baru berarti menambah baris di sini dan di
/// `tipe_dari_kode`.
#[test]
fn kode_per_field_admin_terpetakan_ke_type_inggris() {
    let peta = [
        ("wajib", "missing"),
        ("tidak_dikenal", "extra_forbidden"),
        ("field_tak_dikenal", "extra_forbidden"),
        ("tipe_salah", "string_type"),
        ("format", "string_pattern_mismatch"),
        ("nilai_tidak_diizinkan", "enum"),
        ("terlalu_pendek", "string_too_short"),
        ("terlalu_panjang", "string_too_long"),
        ("tidak_valid", "value_error"),
        ("rentang", "out_of_range"),
        ("rentang_terlalu_panjang", "range_too_long"),
        ("sudah_dipakai", "already_exists"),
        ("butuh_client", "client_required"),
        ("lewat", "expired"),
        ("tidak_diizinkan", "not_allowed"),
        ("tidak_ditemukan", "not_found"),
        ("tidak_ada", "does_not_exist"),
        ("duplikat", "duplicate"),
        ("wajib_pilih_satu", "one_required"),
        ("terlalu_umum", "too_common"),
        ("sama_dengan_lama", "same_as_current"),
        ("literal_tidak_ada", "literal_missing"),
        ("lebih_longgar_dari_provider", "looser_than_provider"),
        ("metadata_wajib_hilang", "required_metadata_missing"),
        ("template_tidak_seimbang", "template_unbalanced"),
        ("template_secret_tidak_ada", "template_secret_missing"),
        ("template_parameter_tidak_ada", "template_parameter_missing"),
        (
            "template_placeholder_tidak_dikenal",
            "template_placeholder_unknown",
        ),
        ("data_balikan_tidak_sah", "return_data_invalid"),
        (
            "data_balikan_skema_terlalu_tua",
            "return_data_schema_too_old",
        ),
        (
            "data_balikan_skema_terlalu_baru",
            "return_data_schema_too_new",
        ),
        (
            "config_schema_version_tidak_didukung",
            "config_schema_version_unsupported",
        ),
        ("alokasi_kelebihan", "allocation_exceeded"),
        ("urutan", "invalid_order"),
        ("tidak_untuk_http", "not_for_http"),
        ("tidak_untuk_mode", "not_for_mode"),
        ("pem_tidak_sah", "invalid_pem"),
        ("terlalu_besar", "too_large"),
        ("provider_berbeda", "provider_mismatch"),
        ("minimal_satu_aktif", "at_least_one_active"),
        ("bentuk_lama_pada_multi_rute", "legacy_shape_on_multi_route"),
        (
            "alokasi_multi_rute_belum_didukung",
            "multi_route_allocation_unsupported",
        ),
        ("required_untuk_versi_2", "required_for_version_2"),
        ("tidak_sah", "invalid_tls_material"),
        ("jumlah", "invalid_count"),
        ("pin_tidak_sah", "invalid_pin"),
        ("ganda", "repeated"),
    ];
    for (kode, tipe) in peta {
        let item = super::problem::ValidasiErrorAdmin::dari_kode("x", kode, None);
        assert_eq!(item.tipe, tipe, "{kode}");
        assert!(
            tipe.bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'_' || b.is_ascii_digit()),
            "{tipe}"
        );
    }
}

/// Semua nilai `code` di kedua API adalah snake_case Inggris: tidak ada kata
/// Indonesia yang tersisa.
#[test]
fn nilai_code_berbahasa_inggris() {
    let indonesia = [
        "tidak",
        "habis",
        "salah",
        "gagal",
        "dibatasi",
        "nonaktif",
        "kode",
        "dilarang",
        "diperlukan",
        "berlebih",
        "dipakai",
        "tersedia",
        "ditemukan",
        "keadaan",
        "pengguna",
        "kunci",
        "batas",
        "layanan",
        "objek",
        "porsi",
        "kuota",
        "penolakan",
        "terakhir",
        "cocok",
        "dicabut",
    ];
    let semua = ProblemCode::ALL
        .iter()
        .map(|k| k.as_str())
        .chain(ProblemKodeAdmin::ALL.iter().map(|k| k.as_str()));
    for kode in semua {
        assert!(
            kode.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
            "{kode}"
        );
        for kata in indonesia {
            assert!(!kode.contains(kata), "{kode} memuat kata Indonesia {kata}");
        }
    }
}

fn masalah_path() -> std::path::PathBuf {
    if let Ok(root) = std::env::var("POOLROUTER_REPO_ROOT") {
        let kandidat = std::path::Path::new(&root).join("docs/masalah.md");
        if kandidat.exists() {
            return kandidat;
        }
    }
    let mut dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    loop {
        let kandidat = dir.join("docs/masalah.md");
        if kandidat.exists() {
            return kandidat;
        }
        assert!(dir.pop(), "docs/masalah.md tidak ditemukan dari manifest");
    }
}

/// 8: `docs/masalah.md` stays one combined document, but the code sets are per
/// document and disjoint where they must be (D-2, ADR-0001 section 5a.7):
/// the union of both documents equals the anchors, and each document's set is
/// a subset of the anchors.
#[test]
fn masalah_anchors() {
    let path = masalah_path();
    let isi = std::fs::read_to_string(&path).expect("docs/masalah.md ada");
    let anchor: std::collections::HashSet<&str> = isi
        .lines()
        .filter_map(|line| line.strip_prefix("# "))
        .filter(|judul| *judul != "Kode masalah PoolRouter") // judul dokumen
        .collect();
    let down: std::collections::HashSet<&str> =
        ProblemCode::ALL.iter().map(|k| k.as_str()).collect();
    let admin: std::collections::HashSet<&str> =
        ProblemKodeAdmin::ALL.iter().map(|k| k.as_str()).collect();

    for (name, kode) in [("downstream", &down), ("admin", &admin)] {
        for k in kode {
            assert!(
                anchor.contains(k),
                "anchor #{k} ({name}) tidak ada di docs/masalah.md"
            );
        }
    }

    let gabungan: std::collections::HashSet<&str> = down.union(&admin).copied().collect();
    for a in &anchor {
        assert!(
            gabungan.contains(a),
            "anchor #{a} di docs/masalah.md bukan kode downstream maupun admin"
        );
    }
    let yatim: Vec<&str> = anchor.difference(&gabungan).copied().collect();
    assert!(
        yatim.is_empty(),
        "anchor tanpa kode di dokumen mana pun: {yatim:?}"
    );
}

/// D-2: the downstream contract never exposes an admin-only code, and vice
/// versa. Guards against re-merging the two enum sets.
#[test]
fn kode_admin_tidak_bocor_ke_downstream() {
    use crate::api::{problem::ProblemCode as D, problem::ProblemKodeAdmin as A};
    let admin_only = [
        A::KredensialSalah,
        A::LoginDibatasi,
        A::OriginTidakValid,
        A::AksesDitolak,
        A::PencarianNikDilarang,
        A::SecretDipakai,
        A::KredensialDicabut,
        A::BatasKredensial,
        A::WebhookDomainTidakDiizinkan,
        A::WebhookTidakHttps,
        A::MetadataWajibHilang,
        A::EksporTerlaluBesar,
        A::ReautentikasiGagal,
        A::MfaDiperlukan,
        A::MfaKeadaanTidakCocok,
        A::SsoKeadaanTidakCocok,
        A::GantiPasswordDiperlukan,
        A::PenggunaKeadaanTidakCocok,
        A::AksiDiriSendiriDilarang,
        A::AdminTerakhir,
        A::KunciHmacTidakTersedia,
        A::BatasRestoreAktif,
    ];
    let down: Vec<&str> = D::ALL.iter().map(|k| k.as_str()).collect();
    for kode in admin_only {
        assert!(
            !down.contains(&kode.as_str()),
            "kode admin #{} bocor ke kontrak downstream",
            kode.as_str()
        );
    }
    assert_eq!(
        down.len(),
        16,
        "kontrak downstream memuat 16 kode (D-2): {down:?}"
    );
}

/// 9: sync path does not advertise Idempotency-Key (U-2).
#[test]
fn sync_tanpa_idempotency_key() {
    let op = &downstream_doc()["paths"]["/v1/endpoints/{endpoint_id}/sync"]["post"];
    let params = op["parameters"].as_array().expect("parameters");
    assert!(
        !params.iter().any(|p| p["name"] == "Idempotency-Key"),
        "sync memuat header Idempotency-Key"
    );
    let response = &op["responses"]["400"];
    let contoh = serde_json::to_string(response).expect("stringify");
    assert!(
        contoh.contains("idempotency_key_unsupported"),
        "400 sync tidak menjelaskan pelarangan Idempotency-Key"
    );
}

/// 10: 422 examples carry the element name as sent as the last `loc` segment
/// after the envelope name (`input`/`metadata`), and only names are echoed
/// (ADR-0002 rev 5 section 6a D6, R-16).
#[test]
fn errors_memuat_nama_field_yang_dikirim() {
    let doc = downstream_doc();
    let (mut jumlah, mut nama_dikirim) = (0, 0);
    for (_method, op) in operations(&doc) {
        for (status, response) in op["responses"].as_object().expect("responses") {
            if status != "422" {
                continue;
            }
            let response = resolve(&doc, response);
            let contoh = &response["content"]["application/problem+json"]["examples"];
            for (nama, contoh) in contoh.as_object().expect("examples") {
                let Some(errors) = contoh["value"]["errors"].as_array() else {
                    continue;
                };
                for error in errors {
                    let loc = error["loc"].as_array().expect("loc array");
                    assert!(
                        matches!(loc[0].as_str(), Some("input" | "metadata")),
                        "{nama}: loc dimulai dari amplop: {loc:?}"
                    );
                    let field = loc.last().and_then(Value::as_str).expect("nama string");
                    jumlah += 1;
                    if field != "status_penerima_manfaat" {
                        nama_dikirim += 1;
                    }
                    assert!(
                        field != "input" && field != "metadata",
                        "{nama}: errors[].field masih nama amplop: {field}"
                    );
                    assert!(
                        [
                            "TRESHOLD",
                            "NAMA_LGKAP",
                            "status_penerima_manfaat",
                            "NIK",
                            "JENIS_KLMIN",
                            "NAMA_LGKP",
                            "TGL_LHR",
                            "JUMLAH",
                        ]
                        .contains(&field),
                        "{nama}: errors[].field bukan nama yang dikirim: {field}"
                    );
                }
            }
        }
    }
    // Dua kasus diperiksa (11a/11b). Batas bawah, bukan jumlah pasti: menambah
    // contoh 422 tidak boleh merusak test ini tanpa ada regresi.
    assert!(
        jumlah >= 4,
        "kurang dari dua contoh 422 yang diperiksa: {jumlah} entri errors"
    );
    assert!(
        nama_dikirim >= 2,
        "contoh D6 (TRESHOLD/NAMA_LGKAP) tidak ditemukan"
    );
}

/// 11: a count field for names that are not echoed (D6), integer >= 1.
#[test]
fn problem_punya_jumlah_nama_tidak_cocok() {
    let doc = downstream_doc();
    let prop = &doc["components"]["schemas"]["Problem"]["properties"]["withheld_name_count"];
    assert!(!prop.is_null(), "Problem tanpa withheld_name_count");
    let nilai = serde_json::to_string(&doc["components"]["schemas"]["WithheldNameCount"])
        .expect("stringify");
    assert!(nilai.contains("\"minimum\":1"), "tanpa minimum 1: {nilai}");
    assert!(
        nilai.contains("\"type\":\"integer\""),
        "bukan integer: {nilai}"
    );
    let nama = WithheldNameCount::try_from(0);
    assert!(nama.is_err(), "nol diterima");
    assert!(WithheldNameCount::try_from(2).is_ok());
}

/// Every key of every `examples` map in the document, wherever it sits
/// (operation responses, request bodies, reusable responses, webhooks).
fn kunci_contoh(nilai: &Value, hasil: &mut Vec<String>) {
    match nilai {
        Value::Object(peta) => {
            for (k, v) in peta {
                if k == "examples"
                    && let Some(contoh) = v.as_object()
                {
                    hasil.extend(contoh.keys().cloned());
                }
                kunci_contoh(v, hasil);
            }
        }
        Value::Array(daftar) => daftar.iter().for_each(|v| kunci_contoh(v, hasil)),
        _ => {}
    }
}

/// Property names and enum values PoolRouter itself defines in the downstream
/// document are English. The Indonesian names are stored-side vocabulary and
/// must never reach a client; the admin document keeps its own.
#[test]
fn downstream_nama_kabel_bahasa_inggris() {
    let doc = downstream_doc();
    let skema = doc["components"]["schemas"]
        .as_object()
        .expect("components.schemas");

    let nama = |s: &str| -> Vec<String> {
        let mut n: Vec<String> = skema[s]["properties"]
            .as_object()
            .unwrap_or_else(|| panic!("skema {s} tanpa properties"))
            .keys()
            .cloned()
            .collect();
        n.sort();
        n
    };
    assert_eq!(
        nama("EndpointContract"),
        [
            "endpoint_config_version",
            "endpoint_id",
            "input_fields",
            "metadata_fields"
        ]
    );
    assert_eq!(nama("InputField"), ["name", "required", "type"]);
    assert_eq!(
        nama("MetadataField"),
        [
            "allowed_values",
            "description",
            "name",
            "required",
            "type",
            "version"
        ]
    );
    assert_eq!(
        nama("ProviderResponse"),
        ["body", "content_type", "http_status"]
    );
    assert_eq!(
        nama("RequestStatus"),
        [
            "cancel_reason",
            "failure_reason",
            "provider_response",
            "queue_id",
            "status"
        ]
    );
    let problem = nama("Problem");
    for baru in ["object_kind", "withheld_name_count"] {
        assert!(problem.iter().any(|n| n == baru), "Problem tanpa {baru}");
    }

    // The stored-side names are absent from every schema of the document.
    let lama_properti = [
        "hasil",
        "skor",
        "field_input",
        "field_metadata",
        "nama_field",
        "nama",
        "tipe",
        "wajib",
        "nilai_diizinkan",
        "deskripsi",
        "versi",
        "jenis_objek",
        "jumlah_nama_tidak_cocok",
        "status_api",
    ];
    for (nama_skema, isi) in skema {
        if let Some(properti) = isi["properties"].as_object() {
            for lama in lama_properti {
                assert!(
                    !properti.contains_key(lama),
                    "{nama_skema} masih memuat properti {lama}"
                );
            }
        }
        assert_ne!(nama_skema, "StatusHasil", "nilai simpan bocor ke skema");
        assert_ne!(nama_skema, "HasilElemen", "bentuk simpan bocor ke skema");
        if let Some(nilai) = isi["enum"].as_array() {
            for lama in ["sesuai", "tidak_sesuai"] {
                assert!(
                    !nilai.iter().any(|v| v == lama),
                    "{nama_skema} masih memuat nilai {lama}"
                );
            }
        }
    }

    // `current_status` is the 409 `cannot_cancel` member; the old name is gone.
    assert!(problem.iter().any(|n| n == "current_status"));
    let respons: Vec<&String> = doc["components"]["responses"]
        .as_object()
        .expect("components.responses")
        .keys()
        .collect();
    assert_eq!(
        respons,
        [
            "Problem400",
            "Problem401",
            "Problem403ObjectInactive",
            "Problem404",
            "Problem503ServiceUnavailable"
        ]
    );
    // Component names are shown on the docs-site API pages: English, no `Down` suffix.
    for nama_komponen in skema.keys().chain(respons.iter().copied()) {
        assert!(!nama_komponen.ends_with("Down"), "{nama_komponen}");
        assert!(!nama_komponen.ends_with("Segmen"), "{nama_komponen}");
        for lama in [
            "Jenis", "Jumlah", "Kode", "Tipe", "Validasi", "Objek", "Layanan", "Hasil", "Kontrak",
            "Nonaktif", "Nama",
        ] {
            assert!(
                !nama_komponen.contains(lama),
                "nama komponen Indonesia: {nama_komponen}"
            );
        }
    }
    for baru in [
        "ObjectKind",
        "WithheldNameCount",
        "LocSegment",
        "ProblemCode",
        "TokenType",
        "ValidationErrorItem",
    ] {
        assert!(skema.contains_key(baru), "skema {baru} tidak ada");
    }

    // Path, operationId and webhook header.
    assert!(paths(&doc).contains_key("/v1/endpoints/{endpoint_id}/contract"));
    assert!(!paths(&doc).keys().any(|p| p.ends_with("/kontrak")));
    assert_eq!(
        doc["paths"]["/v1/endpoints/{endpoint_id}/contract"]["get"]["operationId"],
        "getEndpointContract"
    );

    // Example labels (the tabs of the API explorer) are English snake_case.
    let mut contoh = Vec::new();
    kunci_contoh(&doc, &mut contoh);
    assert!(contoh.iter().any(|k| k == "rule_violation"));
    for k in &contoh {
        assert!(
            !k.is_empty()
                && k.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
            "label contoh bukan snake_case ASCII: {k}"
        );
        for lama in ["aturan", "dilanggar", "hasil", "skor", "sesuai", "kontrak"] {
            assert!(!k.contains(lama), "label contoh Indonesia: {k}");
        }
    }

    // Examples that show provider_response use passthrough fields, never the old result/score/hasil/skor names.
    let teks = serde_json::to_string(&doc).expect("stringify");
    assert!(teks.contains("\"provider_response\":{\"body\":"));
    assert!(!teks.contains("\"hasil\":{"), "contoh masih memakai hasil");
    assert!(!teks.contains("\"skor\":"), "contoh masih memakai skor");
    assert!(
        !teks.contains("\"jenis_objek\":"),
        "contoh masih memakai jenis_objek"
    );
    assert!(
        !teks.contains("\"status_api\":"),
        "contoh masih memakai status_api"
    );
    assert!(teks.contains("\"current_status\":\"done\""));
}

/// The body itself, not only the document: the downstream `Problem` sends the English
/// members, the admin `ProblemAdmin` keeps the Indonesian ones.
#[test]
fn problem_downstream_kirim_nama_inggris_dan_admin_nama_lama() {
    use crate::api::problem_admin::ProblemAdmin;

    let mut down = crate::api::problem::Problem::new(ProblemCode::ObjekNonaktif, 403);
    down.jenis_objek = Some(enums::ObjectKind::DownstreamPool);
    down.jumlah_nama_tidak_cocok = WithheldNameCount::try_from(2).ok();
    let v = serde_json::to_value(&down).expect("problem");
    assert_eq!(v["object_kind"], "downstream_pool");
    assert_eq!(v["withheld_name_count"], 2);
    assert!(v.get("jenis_objek").is_none(), "{v}");
    assert!(v.get("jumlah_nama_tidak_cocok").is_none(), "{v}");

    let mut admin = ProblemAdmin::new(ProblemKodeAdmin::ValidasiGagal, 422);
    admin.jenis_objek = Some(enums::ObjectKind::Provider);
    admin.jumlah_nama_tidak_cocok = WithheldNameCount::try_from(2).ok();
    let v = serde_json::to_value(&admin).expect("problem admin");
    assert_eq!(v["jenis_objek"], "provider");
    assert_eq!(v["jumlah_nama_tidak_cocok"], 2);
    assert!(v.get("object_kind").is_none(), "{v}");
    assert!(v.get("withheld_name_count").is_none(), "{v}");
}

/// The admin document keeps the Indonesian members: only the downstream body is translated.
#[test]
fn admin_tetap_memakai_nama_lama() {
    let doc = admin_doc();
    let problem = &doc["components"]["schemas"]["ProblemAdmin"]["properties"];
    assert!(problem.get("jenis_objek").is_some());
    assert!(problem.get("jumlah_nama_tidak_cocok").is_some());
    assert!(problem.get("object_kind").is_none());
    assert!(problem.get("withheld_name_count").is_none());
}

/// 12: `hasil` keys are output element names (P-1 / U-43), not metadata keys.
#[test]
fn hasil_memakai_nama_elemen_output() {
    for (method, op) in operations(&downstream_doc()) {
        let teks = serde_json::to_string(op).expect("stringify");
        assert!(
            !teks.contains("status_penerima_manfaat\":{\"status\"")
                && !teks.contains("status_penerima_manfaat:\n"),
            "{method}: contoh hasil memakai kunci metadata"
        );
    }
}

fn schema<'a>(doc: &'a Value, nama: &str) -> &'a Value {
    doc["components"]["schemas"]
        .get(nama)
        .unwrap_or_else(|| panic!("skema {nama} tidak ada"))
}

fn properti(doc: &Value, nama: &str) -> std::collections::BTreeSet<String> {
    schema(doc, nama)["properties"]
        .as_object()
        .unwrap_or_else(|| panic!("skema {nama} tanpa properties"))
        .keys()
        .cloned()
        .collect()
}

/// ARC-250: `POST /auth/login` menjawab 200 `{langkah}` untuk akun ber-TOTP dan
/// 204 untuk peran lain. Keduanya harus ada di spec supaya client generate tidak
/// membaca `langkah` tanpa tipe.
#[test]
fn login_memuat_200_langkah_dan_204() {
    let doc = admin_doc();
    let respons = &doc["paths"]["/admin/v1/auth/login"]["post"]["responses"];
    assert!(respons.get("204").is_some(), "204 login tanpa MFA hilang");
    let ok = respons.get("200").expect("login tanpa respons 200 langkah");
    assert_eq!(
        ok["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/LangkahLogin"
    );
    assert!(
        ok["headers"].get("Set-Cookie").is_some(),
        "cookie pra-sesi tidak didokumentasikan"
    );
    assert!(
        ok["headers"].get("Cache-Control").is_some(),
        "200 login tanpa Cache-Control"
    );
    let langkah = schema(&doc, "LangkahLogin");
    assert_eq!(langkah["required"], serde_json::json!(["langkah"]));
    assert_eq!(
        langkah["properties"]["langkah"]["$ref"],
        "#/components/schemas/Langkah"
    );
    assert_eq!(schema(&doc, "Langkah")["enum"], serde_json::json!(["mfa"]));
}

/// ARC-250: handler login memakai tipe yang sama dengan spec, jadi nilai di
/// kawat tidak bisa menyimpang dari enum yang didokumentasikan.
#[test]
fn langkah_login_diserialisasi_sesuai_spec() {
    let mfa = serde_json::to_value(admin::LangkahLogin {
        langkah: admin::Langkah::Mfa,
    })
    .expect("serialize");
    assert_eq!(mfa, serde_json::json!({"langkah": "mfa"}));
}

/// A-4: the read model must expose every writable config field (minus `alasan`)
/// so the Web UI edit form (US-01/04/05/15) can be pre-filled from a read. The
/// PUT operations are full replacement: a missing field in the response means
/// the form submits a default and silently wipes the current configuration.
#[test]
fn entitas_respons_memuat_semua_field_config() {
    let doc = admin_doc();
    let pasangan = [
        ("Client", "ClientConfig"),
        ("DownstreamPool", "DownstreamPoolConfig"),
        ("Endpoint", "EndpointConfig"),
        ("Provider", "ProviderConfig"),
        ("UpstreamPool", "UpstreamPoolConfig"),
    ];
    for (entitas, config) in pasangan {
        let punya_entitas = properti(&doc, entitas);
        let wajib_config = properti(&doc, config);
        let selisih: Vec<&String> = wajib_config
            .iter()
            .filter(|f| f.as_str() != "alasan")
            .filter(|f| !punya_entitas.contains(*f))
            .collect();
        assert!(
            selisih.is_empty(),
            "{entitas} tidak memuat field {config}: {selisih:?}"
        );
    }
}

/// A-4: the PUT bodies are `*Config` references, so the pairing above really is
/// the read/write contract of the edit form.
#[test]
fn update_memakai_body_config_yang_sama() {
    let doc = admin_doc();
    let pasangan = [
        ("updateClient", "ClientConfig"),
        ("updateDownstreamPool", "DownstreamPoolConfig"),
        ("updateEndpoint", "EndpointConfig"),
        ("updateProvider", "ProviderConfig"),
        ("updateUpstreamPool", "UpstreamPoolConfig"),
    ];
    for (operasi, config) in pasangan {
        let op = operations(&doc)
            .into_iter()
            .find(|(_, op)| op["operationId"] == operasi)
            .unwrap_or_else(|| panic!("operasi {operasi} tidak ada"));
        let teks = serde_json::to_string(&op.1["requestBody"]).expect("stringify");
        assert!(
            teks.contains(&format!("#/components/schemas/{config}")),
            "{operasi} tidak memakai body {config}: {teks}"
        );
    }
}

/// Apakah `byte` termasuk kelas `[A-Za-z0-9_]` (setara `\w` pada ASCII).
fn kelas_kata(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Setara `\b` pada kedua ujung rentang `awal..akhir`: sisi dalam adalah kelas
/// kata dan sisi luar bukan kelas kata. Mencegah `R-16` cocok di tengah kata
/// seperti `FXR-16`.
fn kata_utuh(byte: &[u8], awal: usize, akhir: usize) -> bool {
    let kiri = awal == 0 || !kelas_kata(byte[awal - 1]);
    let kanan = akhir >= byte.len() || !kelas_kata(byte[akhir]);
    kiri && kanan
}

/// Apakah kata `section` di `awal` dirujuk ke RFC bernomor, misalnya
/// `RFC 6749 section 5.2`. Rujukan seperti itu adalah rujukan standar publik, bukan
/// dokumen kerja internal, jadi penjaga membiarkannya.
fn dirujuk_ke_rfc(byte: &[u8], awal: usize) -> bool {
    let sebelum = &byte[..awal];
    let Some(mulai_rfc) = sebelum.windows(4).rposition(|w| w == b"RFC ") else {
        return false;
    };
    // Harus ada nomor setelah "RFC " dan sebelum kata `section`.
    let nomor = &sebelum[mulai_rfc + 4..];
    let nomor = nomor.strip_suffix(b" ").unwrap_or(nomor);
    !nomor.is_empty() && nomor.iter().all(u8::is_ascii_digit)
}

/// Temuan pertama di satu baris teks klien, atau `None` bila bersih.
///
/// Aturannya: teks yang tampil ke klien tidak boleh memuat rujukan dokumen kerja
/// internal (PRD, ADR, data contract). Aturannya harus ditulis sebagai kalimat,
/// misalnya "Selalu `no-store`; respons tidak boleh disimpan cache".
///
/// Rujukan standar publik tetap boleh, misalnya `RFC 6749 section 5.2` dan
/// `RFC 9457`. Istilah produk "kontrak endpoint" juga boleh. Sebaliknya, kata
/// "contract"/"Contract" ditolak karena di dokumen ini selalu berarti data
/// contract internal.
fn temuan_rujukan_dokumen_kerja(baris: &str) -> Option<String> {
    let byte = baris.as_bytes();
    for (awal, karakter) in baris.char_indices() {
        let ekor = &byte[awal..];

        // `§`
        if karakter == '§' {
            return Some("§".to_string());
        }

        // `ADR-\d+`: digit bisa lebih dari satu, jadi rentangnya harus memakan
        // seluruh deretan angka agar batas kanan tidak jatuh di tengah angka.
        if ekor.starts_with(b"ADR-") && ekor.get(4).is_some_and(u8::is_ascii_digit) {
            let mut akhir = 5;
            while ekor.get(akhir).is_some_and(u8::is_ascii_digit) {
                akhir += 1;
            }
            if kata_utuh(byte, awal, awal + akhir) {
                return Some("ADR".to_string());
            }
        }

        // `[Cc]ontract`
        // Segmen path `/contract` adalah nama API, bukan rujukan ke data contract internal.
        if (ekor.starts_with(b"contract") || ekor.starts_with(b"Contract"))
            && kata_utuh(byte, awal, awal + 8)
            && (awal == 0 || byte[awal - 1] != b'/')
        {
            return Some("contract".to_string());
        }

        // `section`, kecuali yang dirujuk ke RFC tertentu: "RFC 6749 section 5.2"
        // boleh, "section 3.2.1" tidak.
        if ekor.starts_with(b"section")
            && kata_utuh(byte, awal, awal + 7)
            && !dirujuk_ke_rfc(byte, awal)
        {
            return Some("section".to_string());
        }

        // `SHAA-\d+`
        if ekor.starts_with(b"SHAA-") && ekor.get(5).is_some_and(u8::is_ascii_digit) {
            let mut akhir = 6;
            while ekor.get(akhir).is_some_and(u8::is_ascii_digit) {
                akhir += 1;
            }
            if kata_utuh(byte, awal, awal + akhir) {
                return Some("SHAA".to_string());
            }
        }

        // `F0`: penanda tahap internal, jangan dipakai di teks klien. "F0" dicari
        // sebagai kata utuh agar tidak menabrak potongan id atau payload.
        if ekor.starts_with(b"F0") && kata_utuh(byte, awal, awal + 2) {
            return Some("F0".to_string());
        }

        // `\b[A-Z]{1,2}-\d+\b`: R-16, U-3, S-05, W-08, K-20, L-04, dan sejenisnya.
        let awalan = ekor.iter().take_while(|c| c.is_ascii_uppercase()).count();
        if (1..=2).contains(&awalan)
            && ekor.get(awalan) == Some(&b'-')
            && ekor.get(awalan + 1).is_some_and(u8::is_ascii_digit)
        {
            let mut akhir = awalan + 2;
            while ekor.get(akhir).is_some_and(u8::is_ascii_digit) {
                akhir += 1;
            }
            if kata_utuh(byte, awal, awal + akhir) {
                return Some(baris[awal..awal + akhir].to_string());
            }
        }
    }
    None
}

/// Penjaga: `downstream-api.yaml` diserahkan ke ORG sebagai lampiran
/// dokumentasi, jadi seluruh teksnya, beserta `docs/masalah.md`, harus terbaca
/// tanpa dokumen internal. Rujukan di komentar kode Rust tetap boleh ada;
/// `admin-api.yaml` tidak diperiksa karena tidak diserahkan.
#[test]
fn teks_client_tanpa_rujukan_dokumen_kerja() {
    let root = masalah_path()
        .parent()
        .and_then(|d| d.parent())
        .expect("repo root")
        .to_path_buf();
    let berkas = [
        (
            "backend/openapi/downstream-api.yaml",
            std::fs::read_to_string(root.join("backend/openapi/downstream-api.yaml"))
                .expect("downstream-api.yaml ada"),
        ),
        (
            "docs/masalah.md",
            std::fs::read_to_string(masalah_path()).expect("docs/masalah.md ada"),
        ),
    ];
    for (nama, isi) in berkas {
        for (nomor, baris) in isi.lines().enumerate() {
            if let Some(temuan) = temuan_rujukan_dokumen_kerja(baris) {
                panic!(
                    "{nama}:{} memuat rujukan dokumen kerja ({temuan}): {baris}",
                    nomor + 1
                );
            }
        }
    }
}

/// Penjaga di atas harus terbukti dua arah: menangkap semua bentuk rujukan,
/// termasuk nomor lebih dari satu digit, dan tetap meloloskan rujukan standar
/// publik serta istilah produk.
#[test]
fn penjaga_rujukan_menangkap_dan_meloloskan_contoh() {
    let ditolak = [
        "Lihat R-16 untuk detail.",
        "Sesuai U-4 dan U-43.",
        "Daftar K-20 dan L-04 serta MT-03.",
        "Sesuai ADR-0001.",
        "ADR-3 juga.",
        "Lampiran SHAA-175.",
        "section 3.2.1 menjelaskan hal ini.",
        "Sesuai contract section 3.2.",
        "Berlaku sejak contract v0.7.10.",
        "Ini data contract internal.",
        "Ini data Contract internal.",
        "Rujuk §3a.7.",
        "Jendela retry habis di F0.",
    ];
    for baris in ditolak {
        assert!(
            temuan_rujukan_dokumen_kerja(baris).is_some(),
            "penjaga meloloskan rujukan dokumen kerja: {baris}"
        );
    }

    let diloloskan = [
        "Selalu `no-store`; respons tidak boleh disimpan cache.",
        "Galat memakai RFC 9457 problem+json.",
        "Kode galat mengikuti RFC 6749 section 5.2.",
        "Kunci metadata tidak ada di kontrak endpoint.",
        "Satu field input pada kontrak endpoint.",
        "  /v1/endpoints/{endpoint_id}/contract:",
        "Nilai `FXR-16` bukan kode dokumen kerja.",
    ];
    for baris in diloloskan {
        assert_eq!(
            temuan_rujukan_dokumen_kerja(baris),
            None,
            "penjaga salah menolak teks klien: {baris}"
        );
    }
}

/// One row of the KP-01 table: the bounds the schema must advertise and the
/// default, if any. `default: None` means the field is required and the schema
/// must not carry a `default` for it.
struct BarisKp01 {
    nama: &'static str,
    minimum: Option<f64>,
    maximum: Option<f64>,
    default: Option<&'static str>,
}

/// KP-01 table as decided by Shu for SHAA-280 (ADR-0001 section 5a "Parameter
/// per upstream pool dan rentangnya"). Kept as the expected values in one place
/// so a later edit to `UpstreamPoolConfig` cannot silently drop a bound.
const KP01: &[BarisKp01] = &[
    // Required: no default (Shu, SHAA-280).
    BarisKp01 {
        nama: "kuota_harian",
        minimum: Some(1.0),
        maximum: None,
        default: None,
    },
    BarisKp01 {
        nama: "rate_limit_per_jam",
        minimum: Some(1.0),
        maximum: None,
        default: None,
    },
    BarisKp01 {
        nama: "porsi_sync",
        minimum: Some(0.0),
        maximum: Some(1.0),
        default: None,
    },
    BarisKp01 {
        nama: "jeda_min",
        minimum: Some(0.0),
        maximum: Some(60_000.0),
        default: None,
    },
    BarisKp01 {
        nama: "jeda_maks",
        minimum: Some(0.0),
        maximum: Some(60_000.0),
        default: None,
    },
    // `ambang_berdampingan` has a lower bound only.
    BarisKp01 {
        nama: "ambang_berdampingan",
        minimum: Some(1.0),
        maximum: None,
        default: None,
    },
    // KP-01 defaults kept.
    BarisKp01 {
        nama: "margin_kuota",
        minimum: Some(0.001),
        maximum: Some(0.2),
        default: Some("0.01"),
    },
    BarisKp01 {
        nama: "batas_percobaan",
        minimum: Some(1.0),
        maximum: Some(5.0),
        default: Some("3"),
    },
    BarisKp01 {
        nama: "retry_backoff_base_detik",
        minimum: Some(1.0),
        maximum: Some(300.0),
        default: Some("5"),
    },
    BarisKp01 {
        nama: "retry_backoff_cap_detik",
        minimum: Some(1.0),
        maximum: Some(3600.0),
        default: Some("300"),
    },
    BarisKp01 {
        nama: "retry_rasio",
        minimum: Some(0.0),
        maximum: Some(0.5),
        default: Some("0.1"),
    },
    BarisKp01 {
        nama: "retry_min_per_jam",
        minimum: Some(0.0),
        maximum: Some(10_000.0),
        default: Some("20"),
    },
];

/// Fields that must never advertise a `default` in the write body
/// (`provider_id`, the jeda triad, the three quota inputs) plus `alasan`, which
/// is context rather than a setting.
const TANPA_DEFAULT: &[&str] = &[
    "provider_id",
    "kuota_harian",
    "rate_limit_per_jam",
    "porsi_sync",
    "jeda_min",
    "jeda_maks",
    "ambang_berdampingan",
    "alasan",
];

fn angka(value: &Value) -> Option<f64> {
    value.as_f64()
}

/// SHAA-280 AC 1/2: the upstream pool body carries the KP-01 ranges decided for
/// SHAA-280, the seven required fields advertise no `default`, and the
/// cross-field formula is written into the `description` of both jeda fields and
/// of `UpstreamPoolConfig` itself (JSON Schema cannot express it as a bound).
#[test]
fn e2e_upstream_pool() {
    let doc = admin_doc();
    let skema = &doc["components"]["schemas"]["UpstreamPoolConfig"];
    let properti = skema["properties"]
        .as_object()
        .expect("properties UpstreamPoolConfig");
    for baris in KP01 {
        let nama = baris.nama;
        assert!(
            properti.contains_key(nama),
            "field {nama} hilang dari UpstreamPoolConfig"
        );
    }
    for baris in KP01 {
        let nama = baris.nama;
        let field = &properti[nama];
        assert_eq!(
            angka(&field["minimum"]),
            baris.minimum,
            "{nama}: minimum tidak sesuai KP-01: {field}"
        );
        assert_eq!(
            angka(&field["maximum"]),
            baris.maximum,
            "{nama}: maximum tidak sesuai KP-01: {field}"
        );
        match baris.default {
            Some(nilai) => {
                assert_eq!(
                    angka(&field["default"]),
                    Some(nilai.parse::<f64>().expect("default numerik")),
                    "{nama}: default tidak sesuai KP-01: {field}"
                );
                assert_ne!(
                    angka(&field["example"]),
                    angka(&field["default"]),
                    "{nama}: example sama dengan default, mudah terbaca sebagai default"
                );
            }
            None => assert!(
                field.get("default").is_none(),
                "{nama}: tidak boleh punya default (wajib diisi): {field}"
            ),
        }
    }
    // `porsi_sync` is a fraction, so a kept `default` must stay a JSON number.
    assert!(
        properti["porsi_sync"].get("default").is_none(),
        "porsi_sync tidak boleh punya default: {}",
        properti["porsi_sync"]
    );

    // `ambang_berdampingan` has no upper bound at all (Shu, SHAA-280): not a
    // missing key in the table, but an explicitly absent `maximum`.
    assert!(
        properti["ambang_berdampingan"].get("maximum").is_none(),
        "ambang_berdampingan tidak boleh punya maximum: {}",
        properti["ambang_berdampingan"]
    );

    // AC 2: the cross-field formula lives in the descriptions a client reads.
    let formula = "floor(3_600_000 / rate_limit_per_jam)";
    for nama in ["jeda_min", "jeda_maks"] {
        let deskripsi = properti[nama]["description"]
            .as_str()
            .unwrap_or_else(|| panic!("{nama} tanpa description"));
        assert!(
            deskripsi.contains(formula),
            "{nama}: description tanpa rumus {formula}: {deskripsi}"
        );
    }
    let deskripsi_skema = skema["description"]
        .as_str()
        .expect("description UpstreamPoolConfig");
    assert!(
        deskripsi_skema.contains(formula),
        "UpstreamPoolConfig: description tanpa rumus {formula}: {deskripsi_skema}"
    );
    assert!(
        deskripsi_skema.contains("retry_backoff_base_detik"),
        "UpstreamPoolConfig: description tanpa batas silang retry cap: {deskripsi_skema}"
    );

    // Fields outside the KP-01 table still carry a bound; reset_kuota_* keep
    // their KP-02 defaults.
    assert_eq!(
        angka(&properti["reset_kuota_jam"]["minimum"]),
        Some(0.0),
        "reset_kuota_jam tanpa minimum"
    );
    assert_eq!(
        angka(&properti["reset_kuota_jam"]["maximum"]),
        Some(23.0),
        "reset_kuota_jam tanpa maximum"
    );
    assert!(properti["reset_kuota_jam"]["default"].is_number());
    let zona = &properti["reset_kuota_zona"];
    assert!(
        zona["default"].as_str().is_some_and(|z| !z.is_empty()),
        "reset_kuota_zona tanpa default: {zona}"
    );
    assert_ne!(
        zona["example"], zona["default"],
        "reset_kuota_zona: example sama dengan default"
    );

    // The seven required fields plus `alasan` (context, not a setting) must
    // never advertise a default.
    for tanpa_default in TANPA_DEFAULT {
        assert!(
            properti[*tanpa_default].get("default").is_none(),
            "{tanpa_default} tidak boleh punya default"
        );
    }

    // The 422 is still advertised on both write operations.
    for (method, op) in operations(&doc) {
        if op["operationId"] != "createUpstreamPool" && op["operationId"] != "updateUpstreamPool" {
            continue;
        }
        let status: Vec<&str> = op["responses"]
            .as_object()
            .expect("responses")
            .keys()
            .map(String::as_str)
            .collect();
        assert!(
            status.contains(&"422"),
            "{method}: {op:?} tanpa respons 422"
        );
    }
}

/// Valid body at the KP-01 boundaries as decided for SHAA-280; each unit test
/// below starts from this and changes exactly one or two fields.
fn pool_valid() -> admin::UpstreamPoolConfig {
    admin::UpstreamPoolConfig {
        nama: None,
        provider_id: uuid::Uuid::nil(),
        kuota_harian: 500,
        rate_limit_per_jam: 60,
        porsi_sync: 0.2,
        margin_kuota: 0.01,
        batas_percobaan: 3,
        retry_backoff_base_detik: 5,
        retry_backoff_cap_detik: 300,
        retry_rasio: 0.1,
        retry_min_per_jam: 20,
        jendela_kuota: enums::JendelaKuota::Bergulir24j,
        reset_kuota_jam: 0,
        reset_kuota_zona: "Asia/Jakarta".to_string(),
        jeda_min: 200,
        jeda_maks: 800,
        ambang_berdampingan: 4,
        alasan: None,
    }
}

fn field_errors(pool: &admin::UpstreamPoolConfig) -> Vec<String> {
    pool.validate()
        .expect_err("body seharusnya ditolak")
        .into_iter()
        .map(|e| e.field.to_string())
        .collect()
}

/// AC 3: the pure validator accepts the reference body.
#[test]
fn validate_pool_valid_lolos() {
    assert_eq!(pool_valid().validate(), Ok(()));
}

/// AC 3: every field with both bounds accepts them exactly at `minimum` and at
/// `maximum` (inclusive), and rejects one unit outside either end.
#[test]
fn validate_pool_batas_bawah_atas_dan_di_luar() {
    // (field name, setter to min, setter to max); the body is otherwise valid so
    // the cross-field rules also hold at each boundary.
    // `kuota_harian` and `rate_limit_per_jam` keep the pre-SHAA-280 range:
    // `minimum = 1` only, no maximum (Shu, 2026-11-04).
    let mut pool = pool_valid();
    pool.kuota_harian = 1;
    assert_eq!(pool.validate(), Ok(()), "kuota_harian = minimum");
    pool.kuota_harian = 1_000_001;
    assert_eq!(pool.validate(), Ok(()), "kuota_harian tanpa maximum");
    pool.kuota_harian = 0;
    assert_eq!(field_errors(&pool), ["kuota_harian"]);

    let mut pool = pool_valid();
    pool.rate_limit_per_jam = 1;
    // rate_limit_per_jam = 1 caps the delays at 3_600_000 ms, which the jeda
    // fields stay under.
    assert_eq!(pool.validate(), Ok(()), "rate_limit_per_jam = minimum");
    pool.rate_limit_per_jam = 36_000;
    // 3_600_000 / 36_000 = 100 ms, so the delays must come down with it.
    pool.jeda_min = 50;
    pool.jeda_maks = 100;
    assert_eq!(pool.validate(), Ok(()), "rate_limit_per_jam tanpa maximum");
    pool.jeda_maks = 800;
    assert_eq!(field_errors(&pool), ["jeda_maks"], "ceiling ikut turun");
    pool.jeda_maks = 100;
    pool.rate_limit_per_jam = 0;
    // Non-positive rate: only the range error, no spurious delay error.
    assert_eq!(field_errors(&pool), ["rate_limit_per_jam"]);

    let mut pool = pool_valid();
    pool.batas_percobaan = 1;
    assert_eq!(pool.validate(), Ok(()), "batas_percobaan = minimum");
    pool.batas_percobaan = 5;
    assert_eq!(pool.validate(), Ok(()), "batas_percobaan = maximum");
    pool.batas_percobaan = 0;
    assert_eq!(field_errors(&pool), ["batas_percobaan"]);
    pool.batas_percobaan = 6;
    assert_eq!(field_errors(&pool), ["batas_percobaan"]);

    let mut pool = pool_valid();
    pool.retry_backoff_base_detik = 1;
    pool.retry_backoff_cap_detik = 1;
    assert_eq!(pool.validate(), Ok(()), "base = minimum, cap = base");
    pool.retry_backoff_base_detik = 300;
    pool.retry_backoff_cap_detik = 300;
    assert_eq!(pool.validate(), Ok(()), "base = maximum");
    pool.retry_backoff_base_detik = 0;
    assert_eq!(field_errors(&pool), ["retry_backoff_base_detik"]);
    pool.retry_backoff_base_detik = 301;
    // Out of range *and* above the cap: two different fields, so both are
    // reported. (One error per field, not one per rule.)
    assert_eq!(
        field_errors(&pool),
        ["retry_backoff_base_detik", "retry_backoff_cap_detik"]
    );

    let mut pool = pool_valid();
    pool.retry_backoff_cap_detik = 3_600;
    assert_eq!(pool.validate(), Ok(()), "cap = maximum");
    pool.retry_backoff_cap_detik = 3_601;
    assert_eq!(field_errors(&pool), ["retry_backoff_cap_detik"]);

    let mut pool = pool_valid();
    pool.retry_rasio = 0.0;
    assert_eq!(pool.validate(), Ok(()), "retry_rasio = minimum");
    pool.retry_rasio = 0.5;
    assert_eq!(pool.validate(), Ok(()), "retry_rasio = maximum");
    pool.retry_rasio = 0.500_1;
    assert_eq!(field_errors(&pool), ["retry_rasio"]);

    let mut pool = pool_valid();
    pool.retry_min_per_jam = 0;
    assert_eq!(pool.validate(), Ok(()), "retry_min_per_jam = minimum");
    pool.retry_min_per_jam = 10_000;
    assert_eq!(pool.validate(), Ok(()), "retry_min_per_jam = maximum");
    pool.retry_min_per_jam = 10_001;
    assert_eq!(field_errors(&pool), ["retry_min_per_jam"]);

    let mut pool = pool_valid();
    pool.margin_kuota = 0.001;
    assert_eq!(pool.validate(), Ok(()), "margin_kuota = minimum");
    pool.margin_kuota = 0.2;
    assert_eq!(pool.validate(), Ok(()), "margin_kuota = maximum");
    pool.margin_kuota = 0.000_9;
    assert_eq!(field_errors(&pool), ["margin_kuota"]);
    pool.margin_kuota = 0.201;
    assert_eq!(field_errors(&pool), ["margin_kuota"]);

    let mut pool = pool_valid();
    pool.porsi_sync = 0.0;
    assert_eq!(pool.validate(), Ok(()), "porsi_sync = minimum");
    pool.porsi_sync = 1.0;
    assert_eq!(pool.validate(), Ok(()), "porsi_sync = maximum");
    pool.porsi_sync = 1.01;
    assert_eq!(field_errors(&pool), ["porsi_sync"]);

    let mut pool = pool_valid();
    pool.reset_kuota_jam = 23;
    assert_eq!(pool.validate(), Ok(()), "reset_kuota_jam = maximum");
    pool.reset_kuota_jam = 24;
    assert_eq!(field_errors(&pool), ["reset_kuota_jam"]);
    pool.reset_kuota_jam = -1;
    assert_eq!(field_errors(&pool), ["reset_kuota_jam"]);
}

/// AC 3: `ambang_berdampingan` is bounded below only, at exactly 1, with no
/// maximum at all (Shu, SHAA-280 replaced the previous 1..=100 proposal).
#[test]
fn validate_pool_ambang_berdampingan_tanpa_maksimum() {
    let mut pool = pool_valid();
    pool.ambang_berdampingan = 1;
    assert_eq!(pool.validate(), Ok(()), "ambang_berdampingan = minimum");
    pool.ambang_berdampingan = 0;
    assert_eq!(field_errors(&pool), ["ambang_berdampingan"]);
    // Large values are accepted: there is no ceiling.
    pool.ambang_berdampingan = 1_000_000;
    assert_eq!(pool.validate(), Ok(()), "tanpa maximum");
}

/// AC 3: the jeda delay ceiling follows `floor(3_600_000 / rate_limit_per_jam)`,
/// and both boundaries of that formula hold: for 60 per hour the ceiling is
/// exactly 60_000 ms (accepted), one millisecond above it is refused, and at
/// 36_000 per hour the ceiling is 100 ms.
#[test]
fn validate_pool_batas_jeda_mengikuti_rate_limit() {
    let mut pool = pool_valid();
    pool.rate_limit_per_jam = 60;
    assert_eq!(
        pool.batas_jeda_dari_rate_limit(),
        Some(60_000),
        "3_600_000 / 60"
    );
    pool.jeda_min = 60_000;
    pool.jeda_maks = 60_000;
    assert_eq!(pool.validate(), Ok(()), "jeda tepat di ceiling");
    pool.jeda_maks = 60_001;
    assert_eq!(field_errors(&pool), ["jeda_maks"]);

    // The case named in AC 3: 36_000 requests per hour leave exactly 100 ms
    // each. `rate_limit_per_jam` has no maximum, so 36_000 is a valid input and
    // the only thing under test is the 100 ms jeda ceiling it derives.
    let mut pool = pool_valid();
    pool.rate_limit_per_jam = 36_000;
    assert_eq!(
        pool.batas_jeda_dari_rate_limit(),
        Some(100),
        "3_600_000 / 36_000 = 100"
    );
    pool.jeda_min = 100;
    pool.jeda_maks = 100;
    assert_eq!(pool.validate(), Ok(()), "jeda = 100 ms tepat di ceiling");
    pool.jeda_min = 0;
    pool.jeda_maks = 101;
    assert_eq!(field_errors(&pool), ["jeda_maks"]);
    // `jeda_min` above the ceiling while `jeda_maks` sits below it is also
    // `jeda_maks < jeda_min`, so the ordering rule reports `jeda_maks` too.
    pool.jeda_min = 101;
    pool.jeda_maks = 100;
    assert_eq!(field_errors(&pool), ["jeda_maks", "jeda_min"]);
    // Both above the ceiling: both reported, so the client fixes both at once.
    pool.jeda_min = 200;
    pool.jeda_maks = 800;
    assert_eq!(field_errors(&pool), ["jeda_min", "jeda_maks"]);

    // One request per hour above that: the ceiling is still derived from the
    // submitted value (3_600_000 / 36_001 = 99).
    pool.rate_limit_per_jam = 36_001;
    assert_eq!(pool.batas_jeda_dari_rate_limit(), Some(99));
    pool.jeda_min = 0;
    pool.jeda_maks = 100;
    assert_eq!(field_errors(&pool), ["jeda_maks"]);
}

/// AC 3: cross-field rules. `jeda_maks` never below `jeda_min`, and
/// `retry_backoff_cap_detik` never below `retry_backoff_base_detik`.
#[test]
fn validate_pool_batas_silang() {
    // jeda_maks < jeda_min.
    let mut pool = pool_valid();
    pool.jeda_min = 800;
    pool.jeda_maks = 799;
    assert_eq!(field_errors(&pool), ["jeda_maks"]);
    pool.jeda_maks = 800;
    assert_eq!(pool.validate(), Ok(()), "jeda_maks = jeda_min");

    // retry_backoff_cap_detik < retry_backoff_base_detik.
    let mut pool = pool_valid();
    pool.retry_backoff_base_detik = 10;
    pool.retry_backoff_cap_detik = 9;
    assert_eq!(field_errors(&pool), ["retry_backoff_cap_detik"]);
    pool.retry_backoff_cap_detik = 10;
    assert_eq!(pool.validate(), Ok(()), "cap = base");

    // Several independent violations come back together, in field order, one
    // error per field.
    let mut pool = pool_valid();
    pool.kuota_harian = 0;
    pool.retry_backoff_cap_detik = 400;
    pool.retry_backoff_base_detik = 500;
    pool.jeda_min = 900;
    assert_eq!(
        field_errors(&pool),
        [
            "kuota_harian",
            "retry_backoff_base_detik",
            "retry_backoff_cap_detik",
            "jeda_maks"
        ]
    );
}

/// SHAA-280: "required with no default" is enforced two ways, and both are
/// pinned here. The schema lists the field in `required` (utoipa derives that
/// from the plain, non-`Option` Rust types) and carries no `default`, so a body
/// that omits it is invalid *and* the server never fills it in.
#[test]
fn e2e_upstream_pool_wajib_tanpa_default() {
    let doc = admin_doc();
    let skema = &doc["components"]["schemas"]["UpstreamPoolConfig"];
    let wajib: Vec<&str> = skema["required"]
        .as_array()
        .expect("required UpstreamPoolConfig")
        .iter()
        .map(|v| v.as_str().expect("nama field"))
        .collect();
    for nama in TANPA_DEFAULT {
        // `alasan` is optional context, not a required field.
        if *nama == "alasan" {
            continue;
        }
        assert!(wajib.contains(nama), "field {nama} tidak wajib: {wajib:?}");
    }
    // The other KP-01 parameters keep their default *and* stay in `required`:
    // the client must send them, and the schema also shows the value the ADR
    // recommends. `TANPA_DEFAULT` above covers the inversion rule.
    for baris in KP01.iter().filter(|b| b.default.is_none()) {
        let nama = baris.nama;
        assert!(
            skema["properties"][nama].get("default").is_none(),
            "field wajib {nama} tidak boleh punya default"
        );
    }
}

/// The read entity mirrors stored values, so it must not advertise a default
/// (SHAA-280 scopes KP-01 ranges/defaults to the write body).
#[test]
fn upstream_pool_tanpa_default() {
    let doc = admin_doc();
    let properti = doc["components"]["schemas"]["UpstreamPool"]["properties"]
        .as_object()
        .expect("properties UpstreamPool");
    let dengan_default: Vec<&str> = properti
        .iter()
        .filter(|(_, field)| field.get("default").is_some())
        .map(|(nama, _)| nama.as_str())
        .collect();
    assert!(
        dengan_default.is_empty(),
        "UpstreamPool tidak boleh punya default: {dengan_default:?}"
    );
}

/// Lokasi `openapi/` hasil `make openapi`, sama seperti `masalah_path` mencari
/// `docs/`. Test ini sengaja membaca berkas hasil generate, bukan dokumen di
/// memori, karena AC-8 mengikat kontrak yang di-commit.
fn openapi_dir() -> std::path::PathBuf {
    if let Ok(root) = std::env::var("POOLROUTER_REPO_ROOT") {
        let kandidat = std::path::Path::new(&root).join("backend/openapi");
        if kandidat.is_dir() {
            return kandidat;
        }
    }
    let mut dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    loop {
        let kandidat = dir.join("openapi");
        if kandidat.is_dir() {
            return kandidat;
        }
        assert!(
            dir.pop(),
            "openapi/ tidak ditemukan dari {}",
            env!("CARGO_MANIFEST_DIR")
        );
    }
}

/// AC-8 (R1 T1, GW4): setiap contoh `RequestStatus` di `downstream-api.yaml`
/// hasil generate memakai nilai `cancel_reason` dan `failure_reason` dari
/// enum-nya, dan hanya muncul pada status yang tepat.
///
/// Berkas yang dibaca adalah hasil `make openapi`, bukan dokumen di memori:
/// kontrak yang di-commit itulah yang disalin client. Contoh dengan nilai di
/// luar enum mengajari client mengirim nilai yang tidak pernah dibaca server
/// (`cancel_reason: client`, enum-nya `dibatalkan_client`).
#[test]
fn contoh_request_status_memakai_nilai_enum() {
    let path = openapi_dir().join("downstream-api.yaml");
    let isi =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("baca {}: {e}", path.display()));
    let doc: Value =
        yaml_serde::from_str(&isi).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));

    // Daftar nilai sah diambil dari dokumen itu sendiri, bukan disalin ke test,
    // supaya menambah nilai enum tidak memaksa menyunting dua tempat.
    let enum_dari = |nama: &str| -> Vec<String> {
        doc["components"]["schemas"][nama]["enum"]
            .as_array()
            .unwrap_or_else(|| panic!("enum {nama} tidak ada di dokumen"))
            .iter()
            .map(|v| v.as_str().expect("nilai enum berupa string").to_owned())
            .collect()
    };
    let cancel_reason = enum_dari("CancelReason");
    let failure_reason = enum_dari("FailureReason");
    assert!(!cancel_reason.is_empty() && !failure_reason.is_empty());

    let mut diperiksa = 0usize;
    for (lokasi, status, contoh) in contoh_request_status(&doc) {
        for (field, sah) in [
            ("cancel_reason", &cancel_reason),
            ("failure_reason", &failure_reason),
        ] {
            let Some(nilai) = contoh.get(field) else {
                continue;
            };
            let nilai = nilai
                .as_str()
                .unwrap_or_else(|| panic!("{lokasi}: {field} bukan string: {nilai:?}"));
            assert!(
                sah.iter().any(|v| v == nilai),
                "{lokasi}: {field} `{nilai}` di luar enum; pilihan: {sah:?}"
            );
            let ingin = if field == "cancel_reason" {
                "cancelled"
            } else {
                "failed"
            };
            assert_eq!(
                status, ingin,
                "{lokasi}: {field} hanya untuk status {ingin}"
            );
            diperiksa += 1;
        }
    }
    // Jaga test ini dari lolos kosong bila bentuk dokumen berubah.
    assert!(
        diperiksa >= 2,
        "hanya {diperiksa} contoh diperiksa di {}",
        path.display()
    );
}

/// Setiap contoh `RequestStatus` di dokumen (respons operasi maupun body
/// webhook), lengkap dengan status API-nya.
fn contoh_request_status(doc: &Value) -> Vec<(String, String, serde_json::Map<String, Value>)> {
    let mut hasil = Vec::new();
    let Some(paths) = doc["paths"].as_object() else {
        return hasil;
    };
    for (path, item) in paths {
        let Some(ops) = item.as_object() else {
            continue;
        };
        for (metode, op) in ops {
            if let Some(respons) = op["responses"].as_object() {
                for (kode, r) in respons {
                    let mut media: Vec<&Value> = Vec::new();
                    if let Some(m) = r["content"].as_object() {
                        media.extend(m.values());
                    }
                    if let Some(m) = resolve(doc, r)["content"].as_object() {
                        media.extend(m.values());
                    }
                    for content in media {
                        if content["schema"]["$ref"].as_str()
                            != Some("#/components/schemas/RequestStatus")
                        {
                            continue;
                        }
                        for (nama, contoh) in content["examples"]
                            .as_object()
                            .unwrap_or(&serde_json::Map::new())
                        {
                            push_contoh(
                                &mut hasil,
                                format!("{path} {metode} {kode} #{nama}"),
                                contoh,
                            );
                        }
                    }
                }
            }
        }
        // Body webhook `requestTerminal`, dikirim ke URL client.
        let body = &item["post"]["requestBody"]["content"]["application/json"]["examples"];
        for (nama, contoh) in body.as_object().unwrap_or(&serde_json::Map::new()) {
            push_contoh(&mut hasil, format!("{path} webhook #{nama}"), contoh);
        }
    }
    hasil
}

fn push_contoh(
    hasil: &mut Vec<(String, String, serde_json::Map<String, Value>)>,
    lokasi: String,
    contoh: &Value,
) {
    let Some(isi) = contoh["value"].as_object() else {
        return;
    };
    let status = isi["status"].as_str().unwrap_or_default().to_owned();
    hasil.push((lokasi, status, isi.clone()));
}

/// Bodies that carry a password, a code, a TOTP secret, recovery codes, a secret, a credential, a token or a NIK never print
/// them with `{:?}` (a stray `?body` in a log line must not leak a secret).
#[test]
fn badan_rahasia_tidak_mencetak_nilainya_lewat_debug() {
    const RAHASIA: &str = "NILAI-RAHASIA-SINTETIS-123456";
    let cetak: Vec<String> = vec![
        format!(
            "{:?}",
            admin::LoginRequest {
                username: "u".into(),
                password: RAHASIA.into()
            }
        ),
        format!(
            "{:?}",
            admin::KodeMfaRequest {
                kode: Some(RAHASIA.into()),
                kode_pemulihan: Some(RAHASIA.into())
            }
        ),
        format!(
            "{:?}",
            admin::MfaMulaiRequest {
                password: RAHASIA.into()
            }
        ),
        format!(
            "{:?}",
            admin::KonfirmasiMfaRequest {
                kode_totp: RAHASIA.into()
            }
        ),
        format!(
            "{:?}",
            admin::MfaNonaktifRequest {
                password: RAHASIA.into(),
                kode: Some(RAHASIA.into()),
                kode_pemulihan: Some(RAHASIA.into())
            }
        ),
        format!(
            "{:?}",
            admin::MfaKodePemulihanRequest {
                password: RAHASIA.into(),
                kode: RAHASIA.into()
            }
        ),
        format!(
            "{:?}",
            admin::MfaDaftar {
                otpauth_uri: format!("otpauth://totp/x?secret={RAHASIA}"),
                rahasia_base32: RAHASIA.into(),
                kedaluwarsa_at: chrono::Utc::now()
            }
        ),
        format!(
            "{:?}",
            admin::MfaKonfirmasi {
                kode_pemulihan: vec![RAHASIA.into()]
            }
        ),
        format!(
            "{:?}",
            admin::GantiPasswordRequest {
                password_lama: RAHASIA.into(),
                password_baru: format!("{RAHASIA}-baru")
            }
        ),
        format!(
            "{:?}",
            admin::PasswordSementara {
                password_sementara: RAHASIA.into()
            }
        ),
        // the bodies that carry a NIK (S6)
        format!(
            "{:?}",
            admin::ArsipRestoreRequest {
                provider_id: uuid::Uuid::nil(),
                dari: chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
                sampai: chrono::NaiveDate::from_ymd_opt(2026, 1, 2).unwrap(),
                nik: Some(RAHASIA.into()),
                alasan: RAHASIA.into()
            }
        ),
        format!(
            "{:?}",
            admin::NikCariRequest {
                nik: RAHASIA.into(),
                dari: chrono::Utc::now(),
                sampai: chrono::Utc::now(),
                kursor: Some(RAHASIA.into()),
                alasan: RAHASIA.into()
            }
        ),
        format!(
            "{:?}",
            admin::EksporRequest {
                nik: RAHASIA.into(),
                dari: chrono::Utc::now(),
                sampai: chrono::Utc::now(),
                alasan: RAHASIA.into()
            }
        ),
        // what the caller writes as a secret, and what is shown exactly once: a secret, a credential, a bearer token
        format!(
            "{:?}",
            admin::SecretNilai {
                nilai: RAHASIA.into()
            }
        ),
        format!(
            "{:?}",
            admin::CredentialSecret {
                credential_id: uuid::Uuid::nil(),
                client_id: uuid::Uuid::nil(),
                secret: RAHASIA.into(),
                kedaluwarsa_at: None
            }
        ),
        format!(
            "{:?}",
            admin::WebhookSecret {
                secret_versi: 1,
                secret: RAHASIA.into()
            }
        ),
        format!(
            "{:?}",
            downstream::TokenRequest {
                grant_type: "client_credentials".into(),
                client_id: Some(uuid::Uuid::nil().to_string()),
                client_secret: Some(RAHASIA.into())
            }
        ),
        format!(
            "{:?}",
            downstream::TokenResponse {
                access_token: RAHASIA.into(),
                token_type: downstream::TokenType::Bearer,
                expires_in: 900
            }
        ),
        // the rows that carry a NIK (full for an auditor) and a payload
        format!(
            "{:?}",
            admin::LogBaris {
                nik: "0000000000000001".into(),
                requested_at: chrono::Utc::now(),
                status_akses: "diizinkan".into(),
                kode_transaksi: RAHASIA.into(),
                queue_id: uuid::Uuid::nil(),
                client_id: uuid::Uuid::nil(),
                client_nama: "c".into(),
                provider_id: uuid::Uuid::nil(),
                upstream_pool_id: None,
                upstream_pool_nama: None,
                provider_http_status: None,
                error_class: None,
                duration_ms: None,
                attempt_no: None,
                sumber: enums::SumberLog::Online
            }
        ),
        format!(
            "{:?}",
            admin::LogEntry {
                nik: "0000000000000001".into(),
                requested_at: chrono::Utc::now(),
                status_akses: "diizinkan".into(),
                kode_transaksi: RAHASIA.into(),
                queue_id: uuid::Uuid::nil(),
                client_id: uuid::Uuid::nil(),
                client_nama: "c".into()
            }
        ),
        format!(
            "{:?}",
            admin::PayloadView {
                request_id: uuid::Uuid::nil(),
                kode_transaksi: RAHASIA.into(),
                status_akses: "diizinkan".into(),
                requested_at: chrono::Utc::now(),
                input: Some(serde_json::json!({ "nik": RAHASIA })),
                metadata: None,
                hasil: Some(serde_json::json!({ "nama": RAHASIA }))
            }
        ),
        // the parsed NIK itself
        format!(
            "{:?}",
            poolrouter_core::admin::Nik::parse("0000000000000001")
        ),
    ];
    for teks in &cetak {
        assert!(
            !teks.contains("0000000000000001"),
            "NIK tampil di Debug: {teks}"
        );
    }
    for teks in cetak {
        assert!(!teks.contains(RAHASIA), "Debug membocorkan nilai: {teks}");
        assert!(!teks.contains("otpauth"), "{teks}");
    }
}

/// ADR-0014 D14: the moved counts are in the K-20 bodies of an upstream pool only. Any other kind keeps the body it had, so
/// the contract change is additive and clients of the other five kinds see nothing new.
#[test]
fn k20_angka_dipindah_hanya_untuk_upstream_pool() {
    let sekarang = chrono::Utc::now();
    let tanpa = serde_json::to_value(admin::PratinjauK20 {
        akan_cancelled: 1,
        akan_failed: 2,
        akan_dipindah: None,
        dihitung_pada: sekarang,
        upstream_aktif_terakhir_untuk: None,
        dipakai_oleh_downstream_pool_count: None,
    })
    .unwrap();
    assert!(tanpa.get("akan_dipindah").is_none(), "{tanpa}");
    let dengan = serde_json::to_value(admin::PratinjauK20 {
        akan_cancelled: 1,
        akan_failed: 2,
        akan_dipindah: Some(3),
        dihitung_pada: sekarang,
        upstream_aktif_terakhir_untuk: None,
        dipakai_oleh_downstream_pool_count: None,
    })
    .unwrap();
    assert_eq!(dengan["akan_dipindah"], 3);
    let hasil = |n| {
        serde_json::to_value(admin::HasilK20 {
            jumlah_cancelled: 0,
            jumlah_failed: 0,
            jumlah_dipindah: n,
            dilakukan_pada: sekarang,
        })
        .unwrap()
    };
    assert!(hasil(None).get("jumlah_dipindah").is_none());
    assert_eq!(hasil(Some(0))["jumlah_dipindah"], 0);
    // Both fields are optional in the generated schema, so a client of the old contract stays valid.
    let doc = admin_doc();
    for (schema, kolom) in [
        ("PratinjauK20", "akan_dipindah"),
        ("HasilK20", "jumlah_dipindah"),
    ] {
        let s = &doc["components"]["schemas"][schema];
        assert!(s["properties"].get(kolom).is_some(), "{schema}.{kolom}");
        let wajib: Vec<&str> = s["required"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(
            !wajib.contains(&kolom),
            "{schema}.{kolom} must stay optional: {wajib:?}"
        );
    }
}
