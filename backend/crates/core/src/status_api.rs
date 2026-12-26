//! Pemetaan status internal `request` ke status API downstream (ADR-0001 §4.1,
//! US-17). Satu fungsi murni dipakai endpoint polling dan webhook, supaya kedua
//! jalur tidak pernah menyimpang.
//!
//! Status API hanya mengeluarkan enam nilai (`queued`, `processing`, `done`,
//! `failed`, `expired`, `cancelled`) dan tidak pernah mundur. Pemetaannya
//! ditentukan oleh status internal **dan** `attempt_count`, karena `queued`
//! berarti "belum pernah dikirim ke provider dan masih bisa dibatalkan".

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Status internal baris `request` (`migrations/20261103000002_request_log.sql`,
/// constraint `status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusInternal {
    Queued,
    Dispatched,
    InFlight,
    Done,
    Failed,
    Expired,
    Cancelled,
    Rejected,
}

impl StatusInternal {
    /// Nilai kolom `request.status`.
    pub fn as_str(self) -> &'static str {
        match self {
            StatusInternal::Queued => "queued",
            StatusInternal::Dispatched => "dispatched",
            StatusInternal::InFlight => "in_flight",
            StatusInternal::Done => "done",
            StatusInternal::Failed => "failed",
            StatusInternal::Expired => "expired",
            StatusInternal::Cancelled => "cancelled",
            StatusInternal::Rejected => "rejected",
        }
    }
}

impl std::str::FromStr for StatusInternal {
    type Err = StatusInternalTidakDikenal;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s {
            "queued" => StatusInternal::Queued,
            "dispatched" => StatusInternal::Dispatched,
            "in_flight" => StatusInternal::InFlight,
            "done" => StatusInternal::Done,
            "failed" => StatusInternal::Failed,
            "expired" => StatusInternal::Expired,
            "cancelled" => StatusInternal::Cancelled,
            "rejected" => StatusInternal::Rejected,
            other => return Err(StatusInternalTidakDikenal(other.to_owned())),
        })
    }
}

/// Nilai `request.status` di luar constraint database. Menandakan bug pemanggil
/// atau data yang rusak, bukan input client.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("status internal tidak dikenal: {0}")]
pub struct StatusInternalTidakDikenal(pub String);

/// Status API yang tampil di polling dan webhook. Enam nilai, tidak pernah
/// mundur (ADR-0001 §4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusApi {
    Queued,
    Processing,
    Done,
    Failed,
    Expired,
    Cancelled,
}

impl StatusApi {
    /// Nilai yang dikirim ke client, sama dengan enum `ApiStatus` di
    /// `downstream-api.yaml`.
    pub fn as_str(self) -> &'static str {
        match self {
            StatusApi::Queued => "queued",
            StatusApi::Processing => "processing",
            StatusApi::Done => "done",
            StatusApi::Failed => "failed",
            StatusApi::Expired => "expired",
            StatusApi::Cancelled => "cancelled",
        }
    }
}

/// Hasil pemetaan. `rejected` bukan status API: request itu tidak pernah punya
/// `queue_id`, tidak bisa dipolling, dan tidak dikirimi webhook (S-02).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTerpetakan {
    Status(StatusApi),
    TidakBisaDipolling,
}

/// Pemetaan normatif ADR-0001 §4.1: status internal + `attempt_count` →
/// status API.
///
/// `attempt_count` yang tidak masuk akal untuk statusnya (mis. `in_flight`
/// dengan 0) tetap dipetakan menurut kolom status, karena constraint database
/// sudah menjamin kombinasinya dan klien tidak boleh menerima 500 karenanya.
pub fn status_api(status: StatusInternal, attempt_count: i32) -> StatusTerpetakan {
    use StatusTerpetakan::{Status, TidakBisaDipolling};
    match status {
        // Belum pernah dikirim ke provider: masih bisa dibatalkan.
        StatusInternal::Queued | StatusInternal::Dispatched if attempt_count == 0 => {
            Status(StatusApi::Queued)
        }
        // Menunggu retry: sudah terkirim sekali, pembatalan ditolak 409.
        StatusInternal::Queued | StatusInternal::Dispatched => Status(StatusApi::Processing),
        StatusInternal::InFlight => Status(StatusApi::Processing),
        StatusInternal::Done => Status(StatusApi::Done),
        StatusInternal::Failed => Status(StatusApi::Failed),
        StatusInternal::Expired => Status(StatusApi::Expired),
        StatusInternal::Cancelled => Status(StatusApi::Cancelled),
        StatusInternal::Rejected => TidakBisaDipolling,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Satu baris tabel status API ADR-0001 §4.1.
    struct Baris {
        status: StatusInternal,
        attempt_count: i32,
        ingin: StatusTerpetakan,
        catatan: &'static str,
    }

    fn tabel() -> Vec<Baris> {
        use StatusInternal as I;
        use StatusTerpetakan::{Status as S, TidakBisaDipolling};
        vec![
            Baris {
                status: I::Queued,
                attempt_count: 0,
                ingin: S(StatusApi::Queued),
                catatan: "queued, attempt_count 0",
            },
            Baris {
                status: I::Dispatched,
                attempt_count: 0,
                ingin: S(StatusApi::Queued),
                catatan: "dispatched, attempt_count 0",
            },
            Baris {
                status: I::Queued,
                attempt_count: 1,
                ingin: S(StatusApi::Processing),
                catatan: "queued menunggu retry",
            },
            Baris {
                status: I::Dispatched,
                attempt_count: 3,
                ingin: S(StatusApi::Processing),
                catatan: "dispatched menunggu retry",
            },
            Baris {
                status: I::InFlight,
                attempt_count: 1,
                ingin: S(StatusApi::Processing),
                catatan: "in_flight",
            },
            Baris {
                status: I::Done,
                attempt_count: 1,
                ingin: S(StatusApi::Done),
                catatan: "done",
            },
            Baris {
                status: I::Failed,
                attempt_count: 3,
                ingin: S(StatusApi::Failed),
                catatan: "failed",
            },
            Baris {
                status: I::Expired,
                attempt_count: 0,
                ingin: S(StatusApi::Expired),
                catatan: "expired",
            },
            Baris {
                status: I::Cancelled,
                attempt_count: 0,
                ingin: S(StatusApi::Cancelled),
                catatan: "cancelled",
            },
            Baris {
                status: I::Rejected,
                attempt_count: 0,
                ingin: TidakBisaDipolling,
                catatan: "rejected tidak pernah dipolling",
            },
        ]
    }

    /// AC-7: setiap baris tabel ADR-0001 §4.1 punya kasus di sini.
    #[test]
    fn setiap_baris_tabel_adr_terpetakan() {
        for b in tabel() {
            assert_eq!(
                status_api(b.status, b.attempt_count),
                b.ingin,
                "baris `{}`",
                b.catatan
            );
        }
    }

    /// Status API tidak pernah mundur: urutannya queued → processing → terminal,
    /// dan `attempt_count` hanya bisa menaikkan queued ke processing.
    #[test]
    fn attempt_count_menaikkan_queued_ke_processing_tanpa_mundur() {
        for status in [StatusInternal::Queued, StatusInternal::Dispatched] {
            assert_eq!(
                status_api(status, 0),
                StatusTerpetakan::Status(StatusApi::Queued)
            );
            for n in [1, 2, 10, 100] {
                assert_eq!(
                    status_api(status, n),
                    StatusTerpetakan::Status(StatusApi::Processing),
                    "attempt_count {n}"
                );
            }
        }
    }

    /// Setiap status internal punya pemetaan; tidak ada yang jatuh ke panic atau
    /// nilai tak terdefinisi.
    #[test]
    fn semua_status_internal_terpetakan() {
        let semua = [
            StatusInternal::Queued,
            StatusInternal::Dispatched,
            StatusInternal::InFlight,
            StatusInternal::Done,
            StatusInternal::Failed,
            StatusInternal::Expired,
            StatusInternal::Cancelled,
            StatusInternal::Rejected,
        ];
        let mut dapat_status = Vec::new();
        for s in semua {
            match status_api(s, 0) {
                StatusTerpetakan::Status(api) => dapat_status.push(api.as_str()),
                StatusTerpetakan::TidakBisaDipolling => {
                    assert_eq!(s, StatusInternal::Rejected);
                }
            }
        }
        let unik: std::collections::BTreeSet<_> = dapat_status.into_iter().collect();
        assert_eq!(unik.len(), 6, "enam status API, bukan lebih: {unik:?}");
    }

    /// `rejected` tidak punya `queue_id`, jadi tidak boleh muncul sebagai status
    /// API dalam bentuk apa pun.
    #[test]
    fn rejected_bukan_status_api() {
        for n in [0, 1, 5] {
            assert_eq!(
                status_api(StatusInternal::Rejected, n),
                StatusTerpetakan::TidakBisaDipolling
            );
        }
    }

    #[test]
    fn status_internal_round_trips_through_column_value() {
        for s in [
            StatusInternal::Queued,
            StatusInternal::Dispatched,
            StatusInternal::InFlight,
            StatusInternal::Done,
            StatusInternal::Failed,
            StatusInternal::Expired,
            StatusInternal::Cancelled,
            StatusInternal::Rejected,
        ] {
            assert_eq!(s.as_str().parse::<StatusInternal>().unwrap(), s);
        }
        assert!("InFlight".parse::<StatusInternal>().is_err());
        assert!("unknown".parse::<StatusInternal>().is_err());
    }
}

/// API name of a stored `failure_reason`. The database keeps its own
/// identifiers; polling and the webhook both go through this one function so
/// the API never shows a stored name. An unknown value passes through.
pub fn failure_reason_api(simpan: &str) -> &str {
    match simpan {
        "retry_habis" => "retries_exhausted",
        "provider_error_permanen" => "provider_error",
        "timeout_sync" => "sync_timeout",
        "objek_nonaktif" => "object_inactive",
        lain => lain,
    }
}

/// API name of a stored `cancel_reason`; see [`failure_reason_api`].
pub fn cancel_reason_api(simpan: &str) -> &str {
    match simpan {
        "dibatalkan_client" => "cancelled_by_client",
        "client_nonaktif" => "client_inactive",
        "kredensial_nonaktif" => "credential_inactive",
        "endpoint_nonaktif" => "endpoint_inactive",
        "pool_nonaktif" => "pool_inactive",
        "provider_nonaktif" => "provider_inactive",
        lain => lain,
    }
}

/// Stored and wire representation of a raw HTTP response from an upstream
/// provider (passthrough mode).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderResponseStored {
    pub http_status: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    pub body: Value,
}

/// Sanitize an upstream `Content-Type` header: trim, reject control/CR/LF bytes
/// or non-ASCII characters, require `type/subtype`, and cap at 128 bytes.
pub fn sanitize_content_type(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed
            .bytes()
            .any(|b| !b.is_ascii() || b < 0x20 || b == 0x7f)
    {
        return None;
    }
    let media = trimmed.split(';').next()?.trim();
    let (ty, sub) = media.split_once('/')?;
    if ty.is_empty() || sub.is_empty() || ty.contains(' ') || sub.contains(' ') {
        return None;
    }
    Some(trimmed.to_owned())
}

/// Replace every non-empty secret value in `body` with its `{{secret.<name>}}`
/// placeholder using a single-pass leftmost-longest scan over the original
/// bytes (also catching JSON-escaped variants without re-scanning emitted markers).
pub fn scrub_secret_bytes(body: &[u8], secret: &BTreeMap<String, String>) -> Vec<u8> {
    let mut pola: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    for (nama, nilai) in secret {
        if nilai.is_empty() {
            continue;
        }
        let replacement = format!("{{{{secret.{nama}}}}}").into_bytes();
        let raw = nilai.as_bytes().to_vec();
        pola.push((raw.clone(), replacement.clone()));
        if let Ok(json_str) = serde_json::to_string(nilai)
            && json_str.len() >= 2
        {
            let escaped = &json_str.as_bytes()[1..json_str.len() - 1];
            if escaped != raw.as_slice() {
                pola.push((escaped.to_vec(), replacement));
            }
        }
    }
    if pola.is_empty() || body.is_empty() {
        return body.to_vec();
    }
    // Longest needle first so prefix secrets never leak suffixes of longer secrets.
    pola.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));

    let mut out = Vec::with_capacity(body.len());
    let mut pos = 0;
    while pos < body.len() {
        if let Some((needle, replacement)) = pola
            .iter()
            .find(|(needle, _)| body[pos..].starts_with(needle.as_slice()))
        {
            out.extend_from_slice(replacement);
            pos += needle.len();
        } else {
            out.push(body[pos]);
            pos += 1;
        }
    }
    out
}

/// Convert scrubbed response bytes into a `serde_json::Value` safe for
/// PostgreSQL `jsonb` storage (NUL characters stripped). Valid JSON is stored as
/// its native JSON value; anything else is stored as a UTF-8 string.
pub fn body_bytes_to_json(scrubbed: &[u8]) -> Value {
    let teks = String::from_utf8_lossy(scrubbed);
    let bersih = if teks.contains('\0') {
        std::borrow::Cow::Owned(teks.replace('\0', ""))
    } else {
        teks
    };
    match serde_json::from_str::<Value>(&bersih) {
        Ok(v) if !value_has_nul(&v) => v,
        _ => Value::String(bersih.into_owned()),
    }
}

fn value_has_nul(v: &Value) -> bool {
    match v {
        Value::String(s) => s.contains('\0'),
        Value::Array(a) => a.iter().any(value_has_nul),
        Value::Object(o) => o
            .iter()
            .any(|(k, val)| k.contains('\0') || value_has_nul(val)),
        _ => false,
    }
}

/// Parse a stored `request.output_payload` JSON value into [`ProviderResponseStored`].
pub fn provider_response_from_value(simpan: &Value) -> Option<ProviderResponseStored> {
    serde_json::from_value(simpan.clone()).ok()
}

#[cfg(test)]
mod uji_passthrough {
    use super::*;
    use serde_json::json;

    #[test]
    fn sanitize_content_type_rejects_control_and_long_values() {
        assert_eq!(
            sanitize_content_type(Some(" application/json; charset=utf-8 ")),
            Some("application/json; charset=utf-8".to_owned())
        );
        assert_eq!(sanitize_content_type(Some("")), None);
        assert_eq!(
            sanitize_content_type(Some("text/plain\r\nX-Inject: 1")),
            None
        );
        assert_eq!(sanitize_content_type(Some(&"a".repeat(129))), None);
    }

    #[test]
    fn scrub_secret_bytes_replaces_all_occurrences() {
        let mut secret = BTreeMap::new();
        secret.insert("PASS".to_owned(), "rahasia123".to_owned());
        secret.insert("EMPTY".to_owned(), String::new());
        let out = scrub_secret_bytes(b"a=rahasia123&b=rahasia123", &secret);
        assert_eq!(out, b"a={{secret.PASS}}&b={{secret.PASS}}");
    }

    #[test]
    fn scrub_secret_bytes_handles_overlapping_and_marker_safe_single_pass() {
        let mut secret = BTreeMap::new();
        secret.insert("A_SHORT".to_owned(), "abc".to_owned());
        secret.insert("B_LONG".to_owned(), "abcdef".to_owned());
        secret.insert("C_WORD".to_owned(), "secret".to_owned());
        secret.insert("D_QUOTE".to_owned(), "a\"b".to_owned());
        let out = scrub_secret_bytes(br#"{"v":"abcdef","q":"a\"b","w":"secret"}"#, &secret);
        assert_eq!(
            out,
            br#"{"v":"{{secret.B_LONG}}","q":"{{secret.D_QUOTE}}","w":"{{secret.C_WORD}}"}"#
        );
    }

    #[test]
    fn sanitize_content_type_rejects_non_ascii_and_invalid_media_type() {
        assert_eq!(
            sanitize_content_type(Some("text/plain; charset=utf-8")).as_deref(),
            Some("text/plain; charset=utf-8")
        );
        assert_eq!(
            sanitize_content_type(Some("application/json\u{0080}")),
            None
        );
        assert_eq!(sanitize_content_type(Some("notslash")), None);
    }

    #[test]
    fn body_bytes_to_json_handles_json_text_and_nul() {
        assert_eq!(body_bytes_to_json(br#"{"ok":true}"#), json!({"ok": true}));
        assert_eq!(
            body_bytes_to_json(b"<html>504</html>"),
            json!("<html>504</html>")
        );
        assert_eq!(body_bytes_to_json(b"a\0b"), json!("ab"));
    }

    #[test]
    fn provider_response_round_trips() {
        let val = json!({
            "http_status": 400,
            "content_type": "application/json",
            "body": {"error": "bad"}
        });
        let parsed = provider_response_from_value(&val).unwrap();
        assert_eq!(parsed.http_status, 400);
        assert_eq!(parsed.content_type.as_deref(), Some("application/json"));
        assert_eq!(parsed.body, json!({"error": "bad"}));
        assert!(provider_response_from_value(&json!({"foo": "bar"})).is_none());
    }
}
