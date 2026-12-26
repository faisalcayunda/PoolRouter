//! The claim checks of an ID token whose signature already verified (OpenID Connect Core 3.1.3.7).
//!
//! The signature, the algorithm allow-list and the key lookup are in [`super::klien`]. This module
//! is pure: it takes the verified claim set and the clock and answers with the identity or one
//! closed reason. It does its own time checks because the library's use the wall clock and the
//! admin API injects its clock (so the tests move time instead of sleeping).
//!
//! What is checked, and why each matters:
//! - `iss` equals the configured issuer (a token from another issuer is not ours);
//! - `aud` contains our client id, and with several audiences `azp` must be present and equal it
//!   (a token minted for another client is not ours);
//! - `exp` not past (60 s leeway), `nbf` not in the future (60 s leeway), `iat` not in the future
//!   (60 s leeway) and not older than 10 minutes (a token that old is a replay candidate even if
//!   its `exp` is far away);
//! - `nonce` equals the one stored for this login (binds the token to this browser flow);
//! - the subject claim is a non-empty string the link table can hold.
//!
//! The access token is not looked at. Nothing here logs a claim value.

use chrono::{DateTime, Utc};
use poolrouter_core::admin::oidc::AturanKlaim;
use poolrouter_core::admin::sso::subjek_sah;
use serde_json::{Map, Value};

/// Clock skew tolerated on `exp`, `nbf` and `iat`.
pub const TOLERANSI_DETIK: i64 = 60;
/// How old `iat` may be.
pub const UMUR_MAKS_DETIK: i64 = 10 * 60;

/// The verified identity: the subject (the join key of the link table, never logged) and whether
/// the token proved a second factor under the configured claim rule.
pub struct IdentitasSso {
    pub subjek: String,
    pub mfa_terbukti: bool,
}

// Not derived: the subject must not reach a log line through `{:?}`.
impl std::fmt::Debug for IdentitasSso {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdentitasSso")
            .field("mfa_terbukti", &self.mfa_terbukti)
            .finish_non_exhaustive()
    }
}

/// Why a token is refused. Closed, so it can be a log field and a metric label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlasanTolak {
    /// Not a JWT, or too large, or the claim set is not a JSON object.
    FormatRusak,
    /// The header algorithm is not on the allow-list (`none`, HMAC and anything not configured).
    AlgTidakDiizinkan,
    /// No usable key, or the signature does not verify.
    TandaTanganSalah,
    IssuerSalah,
    AudiensiSalah,
    AzpSalah,
    Kedaluwarsa,
    BelumBerlaku,
    IatTidakWajar,
    NonceSalah,
    SubjekTidakValid,
}

impl AlasanTolak {
    pub const fn label(self) -> &'static str {
        match self {
            Self::FormatRusak => "format_rusak",
            Self::AlgTidakDiizinkan => "alg_tidak_diizinkan",
            Self::TandaTanganSalah => "tanda_tangan_salah",
            Self::IssuerSalah => "issuer_salah",
            Self::AudiensiSalah => "audiensi_salah",
            Self::AzpSalah => "azp_salah",
            Self::Kedaluwarsa => "kedaluwarsa",
            Self::BelumBerlaku => "belum_berlaku",
            Self::IatTidakWajar => "iat_tidak_wajar",
            Self::NonceSalah => "nonce_salah",
            Self::SubjekTidakValid => "subjek_tidak_valid",
        }
    }
}

/// What a token is checked against.
pub struct KonteksToken<'a> {
    pub issuer: &'a str,
    pub client_id: &'a str,
    pub nonce: &'a str,
    pub subject_claim: &'a str,
    pub mfa_claim: Option<&'a AturanKlaim>,
    pub sekarang: DateTime<Utc>,
}

/// A NumericDate: an integer, or a fraction that is floored.
fn detik(v: Option<&Value>) -> Option<i64> {
    let v = v?;
    v.as_i64().or_else(|| v.as_f64().map(|f| f.floor() as i64))
}

fn sama_waktu_tetap(a: &str, b: &str) -> bool {
    aws_lc_rs::constant_time::verify_slices_are_equal(a.as_bytes(), b.as_bytes()).is_ok()
}

pub fn verifikasi_klaim(
    klaim: &Map<String, Value>,
    k: &KonteksToken<'_>,
) -> Result<IdentitasSso, AlasanTolak> {
    let sekarang = k.sekarang.timestamp();

    if klaim.get("iss").and_then(Value::as_str) != Some(k.issuer) {
        return Err(AlasanTolak::IssuerSalah);
    }

    let audiensi: Vec<&str> = match klaim.get("aud") {
        Some(Value::String(s)) => vec![s.as_str()],
        // Every entry must be a string: a non-string makes the whole claim malformed, so it cannot shrink the count
        // that decides whether `azp` is required.
        Some(Value::Array(a)) => match a.iter().map(Value::as_str).collect::<Option<Vec<_>>>() {
            Some(lista) => lista,
            None => return Err(AlasanTolak::AudiensiSalah),
        },
        _ => Vec::new(),
    };
    if !audiensi.contains(&k.client_id) {
        return Err(AlasanTolak::AudiensiSalah);
    }
    match klaim.get("azp") {
        Some(Value::String(azp)) if azp == k.client_id => {}
        Some(_) => return Err(AlasanTolak::AzpSalah),
        None if audiensi.len() > 1 => return Err(AlasanTolak::AzpSalah),
        None => {}
    }

    let exp = detik(klaim.get("exp")).ok_or(AlasanTolak::Kedaluwarsa)?;
    if sekarang > exp + TOLERANSI_DETIK {
        return Err(AlasanTolak::Kedaluwarsa);
    }
    if let Some(nilai) = klaim.get("nbf") {
        let nbf = detik(Some(nilai)).ok_or(AlasanTolak::BelumBerlaku)?;
        if nbf > sekarang + TOLERANSI_DETIK {
            return Err(AlasanTolak::BelumBerlaku);
        }
    }
    let iat = detik(klaim.get("iat")).ok_or(AlasanTolak::IatTidakWajar)?;
    if iat > sekarang + TOLERANSI_DETIK || sekarang - iat > UMUR_MAKS_DETIK {
        return Err(AlasanTolak::IatTidakWajar);
    }

    match klaim.get("nonce").and_then(Value::as_str) {
        Some(n) if !n.is_empty() && sama_waktu_tetap(n, k.nonce) => {}
        _ => return Err(AlasanTolak::NonceSalah),
    }

    let subjek = klaim
        .get(k.subject_claim)
        .and_then(Value::as_str)
        .filter(|s| subjek_sah(s))
        .ok_or(AlasanTolak::SubjekTidakValid)?;

    Ok(IdentitasSso {
        subjek: subjek.to_owned(),
        mfa_terbukti: k.mfa_claim.is_some_and(|r| r.terpenuhi(klaim)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use serde_json::json;

    const ISSUER: &str = "https://sso.example.test/";
    const CLIENT: &str = "poolrouter-admin";
    const NONCE: &str = "nonce-uji-0123456789";

    fn t0() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 18, 8, 0, 0).unwrap()
    }

    fn klaim_sah() -> Map<String, Value> {
        let sekarang = t0().timestamp();
        json!({
            "iss": ISSUER, "aud": CLIENT, "sub": "subjek-1", "nonce": NONCE,
            "iat": sekarang, "exp": sekarang + 300,
        })
        .as_object()
        .cloned()
        .unwrap()
    }

    fn cek(klaim: &Map<String, Value>) -> Result<IdentitasSso, AlasanTolak> {
        let aturan: AturanKlaim = "amr contains otp".parse().unwrap();
        verifikasi_klaim(
            klaim,
            &KonteksToken {
                issuer: ISSUER,
                client_id: CLIENT,
                nonce: NONCE,
                subject_claim: "sub",
                mfa_claim: Some(&aturan),
                sekarang: t0(),
            },
        )
    }

    fn dengan(ubah: impl FnOnce(&mut Map<String, Value>)) -> Result<IdentitasSso, AlasanTolak> {
        let mut k = klaim_sah();
        ubah(&mut k);
        cek(&k)
    }

    #[test]
    fn a_complete_token_gives_the_subject_and_no_second_factor() {
        let id = cek(&klaim_sah()).unwrap();
        assert_eq!(id.subjek, "subjek-1");
        assert!(!id.mfa_terbukti);
        assert!(
            !format!("{id:?}").contains("subjek-1"),
            "Debug must not show the subject"
        );
    }

    #[test]
    fn the_second_factor_follows_the_configured_rule() {
        let id = dengan(|k| {
            k.insert("amr".into(), json!(["pwd", "otp"]));
        })
        .unwrap();
        assert!(id.mfa_terbukti);
        let id = dengan(|k| {
            k.insert("amr".into(), json!(["pwd"]));
        })
        .unwrap();
        assert!(!id.mfa_terbukti);
        // With no rule configured nothing is ever proven.
        let mut k = klaim_sah();
        k.insert("amr".into(), json!(["otp"]));
        let id = verifikasi_klaim(
            &k,
            &KonteksToken {
                issuer: ISSUER,
                client_id: CLIENT,
                nonce: NONCE,
                subject_claim: "sub",
                mfa_claim: None,
                sekarang: t0(),
            },
        )
        .unwrap();
        assert!(!id.mfa_terbukti);
    }

    #[test]
    fn issuer_must_equal_the_configured_one_byte_for_byte() {
        for salah in [
            "https://sso.example.test",
            "https://evil.example.test/",
            "HTTPS://sso.example.test/",
        ] {
            let r = dengan(|k| {
                k.insert("iss".into(), json!(salah));
            });
            assert_eq!(r.unwrap_err(), AlasanTolak::IssuerSalah, "{salah}");
        }
        assert_eq!(
            dengan(|k| {
                k.remove("iss");
            })
            .unwrap_err(),
            AlasanTolak::IssuerSalah
        );
    }

    #[test]
    fn audience_must_contain_our_client_and_azp_rules_hold() {
        assert_eq!(
            dengan(|k| {
                k.insert("aud".into(), json!("klien-lain"));
            })
            .unwrap_err(),
            AlasanTolak::AudiensiSalah
        );
        assert_eq!(
            dengan(|k| {
                k.remove("aud");
            })
            .unwrap_err(),
            AlasanTolak::AudiensiSalah
        );
        // A list that contains us is fine only with `azp` equal to us.
        assert_eq!(
            dengan(|k| {
                k.insert("aud".into(), json!([CLIENT, "lain"]));
            })
            .unwrap_err(),
            AlasanTolak::AzpSalah
        );
        assert!(
            dengan(|k| {
                k.insert("aud".into(), json!([CLIENT, "lain"]));
                k.insert("azp".into(), json!(CLIENT));
            })
            .is_ok()
        );
        assert_eq!(
            dengan(|k| {
                k.insert("aud".into(), json!([CLIENT, "lain"]));
                k.insert("azp".into(), json!("lain"));
            })
            .unwrap_err(),
            AlasanTolak::AzpSalah
        );
        // A single audience with a foreign `azp` is refused too.
        assert_eq!(
            dengan(|k| {
                k.insert("azp".into(), json!("lain"));
            })
            .unwrap_err(),
            AlasanTolak::AzpSalah
        );
        assert!(
            dengan(|k| {
                k.insert("azp".into(), json!(CLIENT));
            })
            .is_ok()
        );
    }

    /// `aud` is a string or an array of strings (RFC 7519). An array with anything else in it is a malformed token, not a list
    /// with fewer audiences: dropping the odd entry would make `[client, 42]` look like a single audience and skip the `azp`
    /// requirement of a multi-audience token.
    #[test]
    fn an_audience_array_with_a_non_string_is_refused_not_trimmed() {
        for aud in [
            json!([CLIENT, 42]),
            json!([CLIENT, null]),
            json!([CLIENT, ["lain"]]),
            json!([CLIENT, {"x": 1}]),
            json!([42, CLIENT]),
        ] {
            assert_eq!(
                dengan(|k| {
                    k.insert("aud".into(), aud.clone());
                })
                .unwrap_err(),
                AlasanTolak::AudiensiSalah,
                "{aud}"
            );
        }
        // all strings still count each one: two strings need `azp`
        assert_eq!(
            dengan(|k| {
                k.insert("aud".into(), json!([CLIENT, "lain"]));
            })
            .unwrap_err(),
            AlasanTolak::AzpSalah
        );
        // a non-string, non-array `aud` is no audience at all
        assert_eq!(
            dengan(|k| {
                k.insert("aud".into(), json!(7));
            })
            .unwrap_err(),
            AlasanTolak::AudiensiSalah
        );
    }

    #[test]
    fn exp_has_sixty_seconds_of_leeway_and_is_required() {
        let s = t0().timestamp();
        assert!(
            dengan(|k| {
                k.insert("exp".into(), json!(s - 60));
            })
            .is_ok()
        );
        assert_eq!(
            dengan(|k| {
                k.insert("exp".into(), json!(s - 61));
            })
            .unwrap_err(),
            AlasanTolak::Kedaluwarsa
        );
        assert_eq!(
            dengan(|k| {
                k.remove("exp");
            })
            .unwrap_err(),
            AlasanTolak::Kedaluwarsa
        );
        assert_eq!(
            dengan(|k| {
                k.insert("exp".into(), json!("besok"));
            })
            .unwrap_err(),
            AlasanTolak::Kedaluwarsa
        );
    }

    #[test]
    fn nbf_is_optional_and_has_sixty_seconds_of_leeway() {
        let s = t0().timestamp();
        assert!(
            dengan(|k| {
                k.insert("nbf".into(), json!(s + 60));
            })
            .is_ok()
        );
        assert_eq!(
            dengan(|k| {
                k.insert("nbf".into(), json!(s + 61));
            })
            .unwrap_err(),
            AlasanTolak::BelumBerlaku
        );
    }

    #[test]
    fn iat_is_required_not_in_the_future_and_not_older_than_ten_minutes() {
        let s = t0().timestamp();
        assert!(
            dengan(|k| {
                k.insert("iat".into(), json!(s - 600));
                k.insert("exp".into(), json!(s + 900));
            })
            .is_ok()
        );
        assert_eq!(
            dengan(|k| {
                k.insert("iat".into(), json!(s - 601));
                k.insert("exp".into(), json!(s + 900));
            })
            .unwrap_err(),
            AlasanTolak::IatTidakWajar
        );
        assert!(
            dengan(|k| {
                k.insert("iat".into(), json!(s + 60));
            })
            .is_ok()
        );
        assert_eq!(
            dengan(|k| {
                k.insert("iat".into(), json!(s + 61));
            })
            .unwrap_err(),
            AlasanTolak::IatTidakWajar
        );
        assert_eq!(
            dengan(|k| {
                k.remove("iat");
            })
            .unwrap_err(),
            AlasanTolak::IatTidakWajar
        );
    }

    #[test]
    fn nonce_must_match_and_never_be_empty_or_missing() {
        for salah in [json!("nonce-lain"), json!(""), json!(5)] {
            assert_eq!(
                dengan(|k| {
                    k.insert("nonce".into(), salah);
                })
                .unwrap_err(),
                AlasanTolak::NonceSalah
            );
        }
        assert_eq!(
            dengan(|k| {
                k.remove("nonce");
            })
            .unwrap_err(),
            AlasanTolak::NonceSalah
        );
    }

    #[test]
    fn the_subject_claim_is_configurable_and_must_be_a_usable_string() {
        for salah in [json!(""), json!("  "), json!(12), json!(null), json!(["a"])] {
            assert_eq!(
                dengan(|k| {
                    k.insert("sub".into(), salah);
                })
                .unwrap_err(),
                AlasanTolak::SubjekTidakValid
            );
        }
        assert_eq!(
            dengan(|k| {
                k.remove("sub");
            })
            .unwrap_err(),
            AlasanTolak::SubjekTidakValid
        );
        assert_eq!(
            dengan(|k| {
                k.insert("sub".into(), json!("x".repeat(256)));
            })
            .unwrap_err(),
            AlasanTolak::SubjekTidakValid
        );
        let mut k = klaim_sah();
        k.insert("nip".into(), json!("199001012020011001"));
        let id = verifikasi_klaim(
            &k,
            &KonteksToken {
                issuer: ISSUER,
                client_id: CLIENT,
                nonce: NONCE,
                subject_claim: "nip",
                mfa_claim: None,
                sekarang: t0(),
            },
        )
        .unwrap();
        assert_eq!(id.subjek, "199001012020011001");
    }
}
