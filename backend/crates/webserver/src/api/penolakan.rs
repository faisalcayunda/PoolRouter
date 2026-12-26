//! Central mapping of non-problem error responses to RFC 9457 `application/problem+json`
//! (DESIGN.md section 1, one error model).
//!
//! axum extractors (`Json`, `Path`, `Query`) and the body-limit layer answer with a plain-text
//! body or an empty one. The text carries serde details that can echo input, so it is never
//! forwarded. This layer rewrites every 4xx/5xx response that is not already
//! `application/problem+json` into the project problem body and keeps the status and headers.
//!
//! For 422 the failing field comes only from two fixed serde phrases, `missing field` and
//! `unknown field`, and only when the name matches `^[A-Za-z0-9_]{1,64}$` (D6); anything else
//! is reported as `body` / `format`. No rejected value ever reaches the response.

use axum::body::{Body, to_bytes};
use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;

use super::problem::{
    Problem, ProblemCode, ProblemKodeAdmin, ValidasiErrorAdmin, ValidationErrorItem,
    detail_validasi,
};
use super::problem_admin::ProblemAdmin;
use crate::downstream::pesan;

const PROBLEM_JSON: &str = "application/problem+json";
/// Rejection texts are short; anything longer is ignored rather than buffered.
const BATAS_TEKS: usize = 8 * 1024;

/// One failing field as found in a rejection text.
type Kolom = (String, &'static str);

/// Which API the response belongs to.
#[derive(Clone, Copy)]
enum Api {
    Admin,
    Downstream,
}

/// Layer function for the admin router.
pub async fn ke_problem_admin(req: Request, next: Next) -> Response {
    petakan(next.run(req).await, Api::Admin).await
}

/// Layer function for the downstream router.
pub async fn ke_problem_downstream(req: Request, next: Next) -> Response {
    petakan(next.run(req).await, Api::Downstream).await
}

async fn petakan(res: Response, api: Api) -> Response {
    let status = res.status();
    if !(status.is_client_error() || status.is_server_error()) || sudah_problem(&res) {
        return res;
    }
    let (mut bagian, body) = res.into_parts();
    let teks = to_bytes(body, BATAS_TEKS)
        .await
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let kolom = if status == StatusCode::UNPROCESSABLE_ENTITY {
        Some(kolom_dari_teks(&teks))
    } else {
        None
    };
    let isi = match api {
        Api::Admin => badan_admin(status, kolom),
        Api::Downstream => badan_downstream(status, kolom),
    };
    bagian.headers.remove(header::CONTENT_LENGTH);
    bagian
        .headers
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(PROBLEM_JSON));
    Response::from_parts(bagian, Body::from(isi))
}

fn sudah_problem(res: &Response) -> bool {
    if res
        .headers()
        .get("x-poolrouter-source")
        .and_then(|v| v.to_str().ok())
        == Some("provider")
    {
        return true;
    }
    res.headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with(PROBLEM_JSON))
}

fn nama_aman(nama: &str) -> bool {
    (1..=64).contains(&nama.len()) && nama.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The failing field of a serde rejection, or `body` / `format` when it cannot be named safely.
pub(crate) fn kolom_dari_teks(teks: &str) -> Vec<Kolom> {
    for (awal, kode) in [
        ("missing field `", "wajib"),
        ("unknown field `", "tidak_dikenal"),
    ] {
        if let Some(mulai) = teks.find(awal) {
            let sisa = &teks[mulai + awal.len()..];
            if let Some(akhir) = sisa.find('`') {
                let nama = &sisa[..akhir];
                if nama_aman(nama) {
                    return vec![(nama.to_owned(), kode)];
                }
            }
        }
    }
    vec![("body".to_owned(), "format")]
}

fn kode_admin(status: StatusCode) -> ProblemKodeAdmin {
    match status {
        StatusCode::UNAUTHORIZED => ProblemKodeAdmin::TidakTerautentikasi,
        StatusCode::FORBIDDEN => ProblemKodeAdmin::AksesDitolak,
        StatusCode::NOT_FOUND => ProblemKodeAdmin::TidakDitemukan,
        s if s.is_server_error() => ProblemKodeAdmin::LayananTidakTersedia,
        _ => ProblemKodeAdmin::ValidasiGagal,
    }
}

fn kode_downstream(status: StatusCode) -> ProblemCode {
    match status {
        StatusCode::UNAUTHORIZED => ProblemCode::TidakTerautentikasi,
        StatusCode::NOT_FOUND => ProblemCode::TidakDitemukan,
        s if s.is_server_error() => ProblemCode::LayananTidakTersedia,
        _ => ProblemCode::ValidasiGagal,
    }
}

/// Message for a generic rejection (`wajib`, `tidak_dikenal`, `format`); the
/// field is `body` when it could not be named safely.
fn pesan_downstream(field: &str, kode: &str) -> (&'static str, String) {
    match kode {
        "wajib" => ("missing", pesan::wajib(field)),
        "tidak_dikenal" => ("extra_forbidden", pesan::body_tak_dikenal(field)),
        _ => ("value_error", pesan::body_format()),
    }
}

fn badan_admin(status: StatusCode, kolom: Option<Vec<Kolom>>) -> Vec<u8> {
    let mut p = ProblemAdmin::new(kode_admin(status), status.as_u16());
    p.errors = kolom.map(|k| {
        k.into_iter()
            .map(|(field, kode)| ValidasiErrorAdmin::dari_kode(&field, kode, None))
            .collect::<Vec<_>>()
    });
    if let Some(e) = &p.errors {
        p.detail = detail_validasi(e.len());
    }
    serde_json::to_vec(&p).unwrap_or_else(|_| b"{}".to_vec())
}

fn badan_downstream(status: StatusCode, kolom: Option<Vec<Kolom>>) -> Vec<u8> {
    let mut p = Problem::new(kode_downstream(status), status.as_u16());
    p.errors = kolom.map(|k| {
        k.into_iter()
            .map(|(field, kode)| {
                let (tipe, msg) = pesan_downstream(&field, kode);
                let loc = if field == "body" {
                    vec!["body".into()]
                } else {
                    vec!["body".into(), field.into()]
                };
                ValidationErrorItem::baru(loc, tipe, msg, None)
            })
            .collect::<Vec<_>>()
    });
    if let Some(e) = &p.errors {
        p.detail = detail_validasi(e.len());
    }
    serde_json::to_vec(&p).unwrap_or_else(|_| b"{}".to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Json;
    use axum::Router;
    use axum::extract::Path;
    use axum::routing::{post, put};
    use serde::Deserialize;
    use tower::ServiceExt;
    use uuid::Uuid;

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Alasan {
        #[allow(dead_code)]
        alasan: String,
    }

    async fn ubah(Path(_id): Path<Uuid>, Json(_b): Json<Alasan>) -> StatusCode {
        StatusCode::NO_CONTENT
    }

    async fn kirim_admin(
        metode: &str,
        uri: &str,
        ctype: Option<&str>,
        body: &str,
    ) -> (StatusCode, String, serde_json::Value) {
        let app = Router::new()
            .route("/x/{id}", put(ubah).post(ubah))
            .layer(axum::middleware::from_fn(ke_problem_admin));
        let mut req = Request::builder().method(metode).uri(uri);
        if let Some(c) = ctype {
            req = req.header(header::CONTENT_TYPE, c);
        }
        let res = app
            .oneshot(req.body(Body::from(body.to_owned())).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let ct = res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let bytes = to_bytes(res.into_body(), 64 * 1024).await.unwrap();
        (
            status,
            ct,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    const ID: &str = "0193b8a2-7c4e-7d10-8a3f-5e6b7c8d9e0f";

    #[tokio::test]
    async fn field_asing_422_problem_tanpa_nilai() {
        let (s, ct, j) = kirim_admin(
            "PUT",
            &format!("/x/{ID}"),
            Some("application/json"),
            r#"{"alasan":"cukup panjang","asing":"RAHASIA-123"}"#,
        )
        .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(ct, "application/problem+json");
        // Admin: no `type` member either; `code` and `errors[].loc/type/msg`.
        assert!(j.get("type").is_none() && j.get("kode").is_none(), "{j}");
        assert_eq!(j["title"], "Unprocessable Entity");
        assert_eq!(j["code"], "validation_error");
        assert_eq!(j["detail"], "The request has 1 validation error.");
        assert_eq!(j["errors"][0]["loc"], serde_json::json!(["asing"]));
        assert_eq!(j["errors"][0]["type"], "extra_forbidden");
        assert!(j["errors"][0]["msg"].is_string());
        assert!(!j.to_string().contains("RAHASIA"), "{j}");
    }

    #[tokio::test]
    async fn field_wajib_hilang_422_menyebut_field() {
        let (s, _, j) =
            kirim_admin("PUT", &format!("/x/{ID}"), Some("application/json"), "{}").await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(j["errors"][0]["loc"], serde_json::json!(["alasan"]));
        assert_eq!(j["errors"][0]["type"], "missing");
    }

    #[tokio::test]
    async fn json_rusak_400_problem() {
        let (s, ct, j) = kirim_admin(
            "PUT",
            &format!("/x/{ID}"),
            Some("application/json"),
            "{bukan json RAHASIA",
        )
        .await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        assert_eq!(ct, "application/problem+json");
        assert_eq!(j["title"], "Bad Request");
        assert_eq!(j["code"], "validation_error");
        assert!(!j.to_string().contains("RAHASIA"), "{j}");
    }

    #[tokio::test]
    async fn content_type_salah_415_problem() {
        let (s, ct, j) = kirim_admin(
            "PUT",
            &format!("/x/{ID}"),
            Some("text/plain"),
            r#"{"alasan":"cukup panjang"}"#,
        )
        .await;
        assert_eq!(s, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(ct, "application/problem+json");
        assert_eq!(j["title"], "Unsupported Media Type");
        assert_eq!(j["code"], "validation_error");
    }

    #[tokio::test]
    async fn uuid_rusak_di_path_400_problem() {
        let (s, ct, j) = kirim_admin(
            "PUT",
            "/x/bukan-uuid-RAHASIA",
            Some("application/json"),
            r#"{"alasan":"cukup panjang"}"#,
        )
        .await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        assert_eq!(ct, "application/problem+json");
        assert_eq!(j["code"], "validation_error");
        assert!(!j.to_string().contains("RAHASIA"), "{j}");
    }

    #[tokio::test]
    async fn alasan_hilang_pada_k20_422_problem() {
        let (s, _, j) =
            kirim_admin("POST", &format!("/x/{ID}"), Some("application/json"), "{}").await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(j["errors"][0]["loc"], serde_json::json!(["alasan"]));
    }

    #[tokio::test]
    async fn respons_yang_sudah_problem_atau_sukses_tidak_diubah() {
        let (s, _, _) = kirim_admin(
            "PUT",
            &format!("/x/{ID}"),
            Some("application/json"),
            r#"{"alasan":"cukup panjang"}"#,
        )
        .await;
        assert_eq!(s, StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn downstream_413_dan_422_problem_down() {
        async fn aksi(Json(_b): Json<Alasan>) -> StatusCode {
            StatusCode::OK
        }
        let app = Router::new()
            .route("/y", post(aksi))
            .layer(axum::middleware::from_fn(ke_problem_downstream));
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/y")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"alasan":"x","asing":1}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let j: serde_json::Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 64 * 1024).await.unwrap()).unwrap();
        assert!(j.get("type").is_none(), "{j}");
        assert!(j.get("kode").is_none(), "{j}");
        assert_eq!(j["title"], "Unprocessable Entity");
        assert_eq!(j["code"], "validation_error");
        assert_eq!(j["detail"], "The request has 1 validation error.");
        assert_eq!(j["errors"][0]["loc"], serde_json::json!(["body", "asing"]));
        assert_eq!(j["errors"][0]["type"], "extra_forbidden");
        assert_eq!(
            j["errors"][0]["msg"],
            "asing is not a member of the request body"
        );
        for terlarang in ["kode", "code", "field", "message", "input"] {
            assert!(j["errors"][0].get(terlarang).is_none(), "{j}");
        }
    }

    #[test]
    fn kolom_hanya_dari_dua_frasa_aman() {
        assert_eq!(
            kolom_dari_teks(
                "Failed to deserialize the JSON body: missing field `alasan` at line 1"
            ),
            vec![("alasan".to_owned(), "wajib")]
        );
        assert_eq!(
            kolom_dari_teks("unknown field `asing`, expected `aktif`"),
            vec![("asing".to_owned(), "tidak_dikenal")]
        );
        // A name outside the safe pattern, and any other text, is never echoed.
        assert_eq!(
            kolom_dari_teks("unknown field `pass word=rahasia`, expected x"),
            vec![("body".to_owned(), "format")]
        );
        assert_eq!(
            kolom_dari_teks("invalid type: string \"rahasia\", expected u32"),
            vec![("body".to_owned(), "format")]
        );
    }

    #[tokio::test]
    async fn passthrough_provider_4xx_5xx_tidak_ditulis_ulang_menjadi_problem() {
        let app = Router::new()
            .route(
                "/provider-422",
                post(|| async {
                    let mut resp = Response::new(Body::from(r#"{"code":"08","msg":"bad"}"#));
                    *resp.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
                    resp.headers_mut().insert(
                        header::CONTENT_TYPE,
                        HeaderValue::from_static("application/json"),
                    );
                    resp.headers_mut().insert(
                        axum::http::HeaderName::from_static("x-poolrouter-source"),
                        HeaderValue::from_static("provider"),
                    );
                    resp
                }),
            )
            .layer(axum::middleware::from_fn(ke_problem_downstream));

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/provider-422")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            res.headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("application/json")
        );
        let body = to_bytes(res.into_body(), 1024).await.unwrap();
        assert_eq!(body.as_ref(), br#"{"code":"08","msg":"bad"}"#);
    }
}
