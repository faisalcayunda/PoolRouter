//! Passthrough response mapping and Retry-After tests.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use poolrouter_adapter_provider::GagalPanggilProvider;
use poolrouter_adapter_provider::client::baca_retry_after;
use poolrouter_adapter_provider::hasil::{ResponsMentah, nilai_hasil};
use poolrouter_core::retry::ErrorClass;
use reqwest::header::HeaderValue;
use serde_json::json;

#[test]
fn http_2xx_json_dan_non_json_diteruskan_sebagai_berhasil() {
    let r_json = ResponsMentah {
        status: 200,
        content_type: Some("application/json".to_owned()),
        body: br#"{"content":[{"NAMA_LGKP":"SESUAI (95)","NIK":"0000000000000001"}]}"#.to_vec(),
        retry_after: None,
    };
    let a = nilai_hasil(&Ok(r_json), &BTreeMap::new());
    assert_eq!(a.status_akses, "berhasil");
    assert_eq!(a.error_class, None);
    assert_eq!(a.http_status, Some(200));
    assert!(a.ada_respons);
    assert_eq!(
        a.output.unwrap()["body"]["content"][0]["NIK"],
        "0000000000000001"
    );

    let r_text = ResponsMentah {
        status: 201,
        content_type: Some("text/plain".to_owned()),
        body: b"ACCEPTED".to_vec(),
        retry_after: None,
    };
    let a_text = nilai_hasil(&Ok(r_text), &BTreeMap::new());
    assert_eq!(a_text.status_akses, "berhasil");
    assert_eq!(a_text.output.unwrap()["body"], json!("ACCEPTED"));
}

#[test]
fn http_non_2xx_tetap_membawa_raw_body_dan_klasifikasi_error() {
    let kasus = [
        (400, ErrorClass::Lainnya),
        (401, ErrorClass::AuthDitolak),
        (403, ErrorClass::AuthDitolak),
        (422, ErrorClass::Lainnya),
        (429, ErrorClass::RateLimitProvider),
        (500, ErrorClass::ProviderSementara),
        (502, ErrorClass::ProviderSementara),
        (503, ErrorClass::ProviderSementara),
        (504, ErrorClass::ProviderSementara),
    ];
    for (status, kelas) in kasus {
        let r = ResponsMentah {
            status,
            content_type: Some("application/json".to_owned()),
            body: br#"{"err":"upstream"}"#.to_vec(),
            retry_after: None,
        };
        let a = nilai_hasil(&Ok(r), &BTreeMap::new());
        assert_eq!(a.status_akses, "gagal_provider");
        assert_eq!(a.error_class, Some(kelas));
        assert_eq!(a.http_status, Some(status));
        assert!(a.ada_respons);
        assert_eq!(
            a.raw_body.as_deref(),
            Some(br#"{"err":"upstream"}"#.as_slice())
        );
        assert_eq!(a.output.as_ref().unwrap()["http_status"], status);
    }
}

#[test]
fn gema_secret_disamarkan_di_raw_body_dan_stored_output() {
    let mut secret = BTreeMap::new();
    secret.insert("USER_ID".to_owned(), "uid-rahasia".to_owned());
    let r = ResponsMentah {
        status: 400,
        content_type: Some("application/json".to_owned()),
        body: br#"{"echo":"uid-rahasia"}"#.to_vec(),
        retry_after: None,
    };
    let a = nilai_hasil(&Ok(r), &secret);
    let raw = String::from_utf8(a.raw_body.unwrap()).unwrap();
    assert!(!raw.contains("uid-rahasia"));
    assert!(raw.contains("{{secret.USER_ID}}"));
    assert_eq!(a.output.unwrap()["body"]["echo"], "{{secret.USER_ID}}");
}

#[test]
fn transport_gagal_tidak_membawa_respons() {
    for (err, kelas, akses) in [
        (
            GagalPanggilProvider::Timeout,
            ErrorClass::Timeout,
            "gagal_jaringan",
        ),
        (
            GagalPanggilProvider::Koneksi("reset".to_owned()),
            ErrorClass::Koneksi,
            "gagal_jaringan",
        ),
        (
            GagalPanggilProvider::Tls("bad cert".to_owned()),
            ErrorClass::Tls,
            "gagal_jaringan",
        ),
        (
            GagalPanggilProvider::ResponsTidakValid("terlalu besar".to_owned()),
            ErrorClass::ResponsTidakValid,
            "gagal_provider",
        ),
    ] {
        let a = nilai_hasil(&Err(err), &BTreeMap::new());
        assert_eq!(a.status_akses, akses);
        assert_eq!(a.error_class, Some(kelas));
        assert!(!a.ada_respons);
        assert!(a.http_status.is_none());
        assert!(a.output.is_none());
        assert!(a.raw_body.is_none());
    }
}

#[test]
fn retry_after_detik_dan_tanggal_http() {
    let now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    assert_eq!(
        baca_retry_after(Some(&HeaderValue::from_static("12")), now),
        Some(Duration::from_secs(12))
    );
    assert_eq!(
        baca_retry_after(Some(&HeaderValue::from_static("sampah")), now),
        None
    );
    let _ = SystemTime::now();
}
