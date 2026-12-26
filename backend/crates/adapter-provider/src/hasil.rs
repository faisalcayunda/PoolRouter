//! Respons mentah provider dan pemetaannya ke `status_akses`/`error_class`
//! dalam mode passthrough (as-is) untuk jalur sync dan async. Murni: tanpa
//! database, tanpa jam, tanpa jaringan.

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use poolrouter_core::retry::ErrorClass;
use poolrouter_core::status_api::{body_bytes_to_json, scrub_secret_bytes};
use serde_json::{Value, json};

use crate::{GagalPanggilProvider, dari_status_http, kelas_error};

/// Respons HTTP apa pun kodenya. Klasifikasi ada di [`nilai_hasil`].
#[derive(Clone, PartialEq, Eq)]
pub struct ResponsMentah {
    pub status: u16,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
    /// `Retry-After` provider, hanya dibaca untuk 429 dan 503 (ADR-0014 D3);
    /// selain itu `None`.
    pub retry_after: Option<Duration>,
}

impl fmt::Debug for ResponsMentah {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResponsMentah")
            .field("status", &self.status)
            .field("content_type", &self.content_type)
            .field("panjang_body", &self.body.len())
            .field("retry_after", &self.retry_after)
            .finish()
    }
}

impl ResponsMentah {
    /// SHA-256 body mentah sebagai 64 hex huruf kecil, bentuk
    /// `transaction_log.response_hash`. Dihitung atas byte yang diterima,
    /// sebelum penyamaran secret, sehingga tetap berguna sebagai bukti pada
    /// `log_mode = metadata_only` (body tidak disimpan).
    pub fn sha256_hex(&self) -> String {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(&self.body))
    }
}

/// Hasil satu percobaan, siap ditulis ke `transaction_log` dan diteruskan
/// ke client (raw bytes di jalur sync, `output` JSON terstruktur di jalur async).
#[derive(Debug, Clone, PartialEq)]
pub struct Akhir {
    /// `berhasil`, `gagal_provider`, atau `gagal_jaringan`.
    pub status_akses: &'static str,
    pub error_class: Option<ErrorClass>,
    pub http_status: Option<u16>,
    /// `Content-Type` provider yang sudah disanitasi, bila ada.
    pub content_type: Option<String>,
    /// Body mentah yang sudah di-scrub secret-nya, untuk diteruskan as-is di jalur sync.
    pub raw_body: Option<Vec<u8>>,
    /// Provider menjawab (ada respons HTTP); mengisi `responded_at`.
    pub ada_respons: bool,
    /// Bentuk terstruktur `{ http_status, content_type?, body }` untuk disimpan di
    /// `request.output_payload` (baik saat `done` maupun saat `failed` bila ada
    /// respons HTTP dari provider).
    pub output: Option<Value>,
    /// `Retry-After` dari respons provider (429/503) bila terbaca.
    pub retry_after: Option<Duration>,
}

fn gagal_transport(kelas: ErrorClass) -> Akhir {
    let status_akses = match kelas {
        ErrorClass::Timeout | ErrorClass::Koneksi | ErrorClass::Tls => "gagal_jaringan",
        _ => "gagal_provider",
    };
    Akhir {
        status_akses,
        error_class: Some(kelas),
        http_status: None,
        content_type: None,
        raw_body: None,
        ada_respons: false,
        output: None,
        retry_after: None,
    }
}

fn bentuk_tersimpan(status: u16, content_type: Option<&str>, scrubbed: &[u8]) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("http_status".to_owned(), json!(status));
    if let Some(ct) = content_type {
        obj.insert("content_type".to_owned(), json!(ct));
    }
    obj.insert("body".to_owned(), body_bytes_to_json(scrubbed));
    Value::Object(obj)
}

/// Petakan hasil panggilan dalam mode passthrough:
/// - Transport error (`Err`): tanpa respons HTTP.
/// - HTTP `2xx`: `berhasil`, body diteruskan apa adanya (dengan secret scrubbed).
/// - HTTP non-`2xx`: `gagal_provider` (untuk retry/circuit breaker), namun tetap
///   membawa `raw_body`, `content_type`, dan `output` agar bisa diteruskan apa
///   adanya ke client.
pub fn nilai_hasil(
    hasil: &Result<ResponsMentah, GagalPanggilProvider>,
    secret: &BTreeMap<String, String>,
) -> Akhir {
    let respons = match hasil {
        Err(g) => return gagal_transport(kelas_error(g)),
        Ok(r) => r,
    };
    let scrubbed = scrub_secret_bytes(&respons.body, secret);
    let stored = bentuk_tersimpan(respons.status, respons.content_type.as_deref(), &scrubbed);
    let (status_akses, error_class, retry_after) = if (200..300).contains(&respons.status) {
        ("berhasil", None, None)
    } else {
        (
            "gagal_provider",
            Some(kelas_error(&dari_status_http(respons.status))),
            respons.retry_after,
        )
    };
    Akhir {
        status_akses,
        error_class,
        http_status: Some(respons.status),
        content_type: respons.content_type.clone(),
        raw_body: Some(scrubbed),
        ada_respons: true,
        output: Some(stored),
        retry_after,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_hex_atas_byte_mentah_huruf_kecil_64_karakter() {
        let r = ResponsMentah {
            status: 503,
            content_type: None,
            body: b"abc".to_vec(),
            retry_after: None,
        };
        assert_eq!(
            r.sha256_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let kosong = ResponsMentah {
            status: 204,
            content_type: None,
            body: Vec::new(),
            retry_after: None,
        };
        assert_eq!(
            kosong.sha256_hex(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn passthrough_menjaga_body_2xx_dan_non_2xx_serta_menyamarkan_secret() {
        let mut secret = BTreeMap::new();
        secret.insert("PASS".to_owned(), "s3cr3t".to_owned());
        let ok = ResponsMentah {
            status: 200,
            content_type: Some("application/json".to_owned()),
            body: br#"{"echo":"s3cr3t","content":[{"NIK":"3273000000000001"}]}"#.to_vec(),
            retry_after: None,
        };
        let a_ok = nilai_hasil(&Ok(ok), &secret);
        assert_eq!(a_ok.status_akses, "berhasil");
        assert_eq!(a_ok.error_class, None);
        assert_eq!(a_ok.http_status, Some(200));
        assert!(a_ok.ada_respons);
        let raw = String::from_utf8(a_ok.raw_body.unwrap()).unwrap();
        assert!(!raw.contains("s3cr3t"));
        assert!(raw.contains("{{secret.PASS}}"));
        assert!(raw.contains("3273000000000001"));
        assert_eq!(
            a_ok.output.unwrap(),
            json!({
                "http_status": 200,
                "content_type": "application/json",
                "body": {"echo": "{{secret.PASS}}", "content": [{"NIK": "3273000000000001"}]}
            })
        );

        let err = ResponsMentah {
            status: 504,
            content_type: Some("text/html".to_owned()),
            body: b"<html>gateway timeout</html>".to_vec(),
            retry_after: None,
        };
        let a_err = nilai_hasil(&Ok(err), &secret);
        assert_eq!(a_err.status_akses, "gagal_provider");
        assert_eq!(a_err.error_class, Some(ErrorClass::ProviderSementara));
        assert_eq!(a_err.http_status, Some(504));
        assert!(a_err.ada_respons);
        assert_eq!(
            a_err.output.unwrap(),
            json!({
                "http_status": 504,
                "content_type": "text/html",
                "body": "<html>gateway timeout</html>"
            })
        );
    }

    #[test]
    fn transport_gagal_tidak_membawa_respons() {
        let a = nilai_hasil(&Err(GagalPanggilProvider::Timeout), &BTreeMap::new());
        assert_eq!(a.status_akses, "gagal_jaringan");
        assert_eq!(a.error_class, Some(ErrorClass::Timeout));
        assert!(!a.ada_respons);
        assert!(a.output.is_none());
        assert!(a.raw_body.is_none());
    }
}
