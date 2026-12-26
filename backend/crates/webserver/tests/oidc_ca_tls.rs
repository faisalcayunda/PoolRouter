//! `POOLROUTER_OIDC_CA_FILE` end to end: the identity provider client trusts an extra CA for an
//! issuer on a private PKI, and trusts nothing else it was not given (ADR-0011).
//!
//! A local HTTPS mock serves one discovery document with a certificate signed by a CA made at test
//! time. Without the CA the client must refuse the connection (`TidakTersedia`); with it the
//! discovery succeeds. This needs no PostgreSQL and no Redis: building the client and asking for
//! the authorization URL never touch either.

use std::sync::Arc;

use chrono::Utc;
use poolrouter_core::admin::oidc::AlgIdToken;
use poolrouter_core::config::{MetodeAuthKlien, OidcConfig};
use poolrouter_webserver::admin::oidc::{BatasCache, GalatIdp, Layanan, Mode};
use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, KeyPair};
use secrecy::SecretString;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls;
use tokio_rustls::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};

/// A CA and a server certificate for 127.0.0.1 signed by it, and a mock that serves discovery.
async fn mock_penemuan_https() -> (String, String) {
    let ca_key = KeyPair::generate().unwrap();
    let mut ca_params = CertificateParams::new(Vec::new()).unwrap();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params
        .distinguished_name
        .push(DnType::CommonName, "uji-ca-oidc");
    let ca = ca_params.self_signed(&ca_key).unwrap();
    let key = KeyPair::generate().unwrap();
    let cert = CertificateParams::new(vec!["127.0.0.1".to_owned()])
        .unwrap()
        .signed_by(&key, &ca, &ca_key)
        .unwrap();

    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![cert.der().clone()],
        PrivateKeyDer::from(PrivatePkcs8KeyDer::from(key.serialize_der())),
    )
    .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!(
        "https://127.0.0.1:{}/idp",
        listener.local_addr().unwrap().port()
    );
    let dokumen = json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/authorize"),
        "token_endpoint": format!("{issuer}/token"),
        "jwks_uri": format!("{issuer}/jwks"),
    })
    .to_string();
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                break;
            };
            let acceptor = acceptor.clone();
            let dokumen = dokumen.clone();
            tokio::spawn(async move {
                let Ok(mut aliran) = acceptor.accept(tcp).await else {
                    return;
                };
                let mut buf = [0u8; 4096];
                let mut diterima = Vec::new();
                while !diterima.windows(4).any(|w| w == b"\r\n\r\n") {
                    match aliran.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => diterima.extend_from_slice(&buf[..n]),
                    }
                }
                let respons = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{dokumen}",
                    dokumen.len()
                );
                let _ = aliran.write_all(respons.as_bytes()).await;
                let _ = aliran.shutdown().await;
            });
        }
    });
    (issuer, ca.pem())
}

fn konfigurasi(issuer: &str, ca_pem: Option<String>) -> OidcConfig {
    OidcConfig {
        issuer: issuer.to_owned(),
        client_id: "poolrouter-admin".to_owned(),
        metode_auth: MetodeAuthKlien::SecretPost,
        client_secret: Some(SecretString::from("secret-klien-uji".to_owned())),
        client_key: None,
        client_key_id: None,
        scope: "openid".to_owned(),
        subject_claim: "sub".to_owned(),
        mfa_claim: None,
        algs: vec![AlgIdToken::Rs256],
        ca_pem,
    }
}

fn layanan(cfg: &OidcConfig) -> Result<Layanan, String> {
    Layanan::baru(
        cfg,
        "https://ui.example.test",
        redis::Client::open("redis://127.0.0.1:1/").unwrap(),
        BatasCache::default(),
    )
}

#[tokio::test]
async fn issuer_dengan_ca_internal_hanya_dipercaya_bila_ca_nya_diberikan() {
    let (issuer, ca_pem) = mock_penemuan_https().await;

    // Without the CA the system roots do not know the issuer's certificate: the client refuses.
    let tanpa_ca = layanan(&konfigurasi(&issuer, None)).expect("klien dibangun tanpa jaringan");
    let hasil = tanpa_ca
        .url_otorisasi("state", "nonce", "tantangan", Mode::Login, Utc::now())
        .await;
    assert_eq!(hasil.unwrap_err(), GalatIdp::TidakTersedia);

    // With it, the discovery over TLS succeeds and the authorization URL is built from it.
    let dengan_ca = layanan(&konfigurasi(&issuer, Some(ca_pem))).expect("klien dengan CA");
    let url = dengan_ca
        .url_otorisasi("state-1", "nonce-1", "tantangan-1", Mode::Login, Utc::now())
        .await
        .expect("discovery lewat TLS dengan CA tambahan");
    assert!(url.starts_with(&format!("{issuer}/authorize?")), "{url}");
    assert!(url.contains("code_challenge_method=S256") && url.contains("state=state-1"));
}

#[tokio::test]
async fn berkas_ca_yang_bukan_sertifikat_menggagalkan_start_dengan_nama_variabel() {
    let galat = layanan(&konfigurasi(
        "https://sso.example.test/",
        Some("bukan sertifikat sama sekali".to_owned()),
    ))
    .err()
    .expect("CA rusak harus ditolak saat membangun klien");
    assert!(galat.contains("POOLROUTER_OIDC_CA_FILE"), "{galat}");
    assert!(!galat.contains("bukan sertifikat"));
}
