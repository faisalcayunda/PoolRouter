//! Dokumen provider hasil `seed dukcapil` (ARC-237) harus terbaca parser runtime
//! dalam mode passthrough.

use std::collections::BTreeMap;

use poolrouter_adapter_provider::dokumen::baca_dokumen_provider;
use poolrouter_adapter_provider::hasil::{ResponsMentah, nilai_hasil};
use poolrouter_core::admin::seed_dukcapil::dokumen_provider;
use serde_json::json;

#[test]
fn dokumen_seed_dukcapil_terbaca_parser_runtime() {
    let hasil = baca_dokumen_provider(&dokumen_provider());
    assert!(hasil.is_ok(), "{hasil:?}");
}

#[test]
fn seed_dukcapil_meneruskan_respons_dukcapil_apa_adanya() {
    let body_13 = json!({
        "content": [{
            "RESPONSE_CODE": "13",
            "RESPONSE_DESC": "Data Tidak Ditemukan, NIK tidak terdapat di database Kependudukan"
        }],
        "lastPage": true,
        "numberOfElements": 1,
        "totalElements": 1
    });
    let r = ResponsMentah {
        status: 200,
        content_type: Some("application/json".to_owned()),
        body: body_13.to_string().into_bytes(),
        retry_after: None,
    };
    let akhir = nilai_hasil(&Ok(r), &BTreeMap::new());
    assert_eq!(akhir.status_akses, "berhasil");
    assert_eq!(akhir.error_class, None);
    assert_eq!(akhir.output.unwrap()["body"], body_13);
}
