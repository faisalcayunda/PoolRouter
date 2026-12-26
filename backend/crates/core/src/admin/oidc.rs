//! Pure OIDC settings shared by the config loader and the webserver (ADR-0011): the claim rule that
//! proves a second factor, and the ID token signature algorithms that may be accepted.
//!
//! Nothing here talks to a network or holds a secret. The webserver's `admin::oidc` module does
//! the protocol work; this module only owns the two small grammars an operator writes in the
//! environment, so a typo is refused at startup instead of silently never matching.

use std::str::FromStr;

use serde_json::{Map, Value};

/// Longest claim name accepted in `POOLROUTER_OIDC_MFA_CLAIM` and `POOLROUTER_OIDC_SUBJECT_CLAIM`.
pub const PANJANG_MAKS_NAMA_KLAIM: usize = 128;

/// An ID token signature algorithm the operator allows (`POOLROUTER_OIDC_ID_TOKEN_ALGS`).
/// Closed on purpose: `none` and every HMAC algorithm can never be configured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlgIdToken {
    Rs256,
    Es256,
}

impl AlgIdToken {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rs256 => "RS256",
            Self::Es256 => "ES256",
        }
    }
}

impl FromStr for AlgIdToken {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        match s {
            "RS256" => Ok(Self::Rs256),
            "ES256" => Ok(Self::Es256),
            _ => Err(()),
        }
    }
}

/// How a claim is compared with the configured value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperasiKlaim {
    /// The claim is a list and one element equals the value. A string claim counts as a list of
    /// one, so `acr contains aal2` and `acr equals aal2` agree on a string `acr`.
    Contains,
    /// The claim is a string equal to the value. A list never matches.
    Equals,
}

/// `POOLROUTER_OIDC_MFA_CLAIM`: the rule that says the ID token proves a second factor.
///
/// Syntax, one rule, whitespace separated: `<claim> contains <value>` or `<claim> equals <value>`.
/// `<claim>` is a top-level claim name; `<value>` is the rest of the text, compared exactly
/// (case sensitive, no wildcards). Examples: `amr contains otp`, `acr equals aal2`.
///
/// A rule that is not satisfied, a missing claim and a claim of another JSON type all mean "no
/// second factor proven": the user then owes the local TOTP code if one is enrolled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AturanKlaim {
    klaim: String,
    operasi: OperasiKlaim,
    nilai: String,
}

/// The text is not `<claim> contains|equals <value>`. Carries nothing from the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AturanKlaimTidakValid;

impl std::fmt::Display for AturanKlaimTidakValid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("expected `<claim> contains <value>` or `<claim> equals <value>`")
    }
}

impl std::error::Error for AturanKlaimTidakValid {}

/// A claim name: visible ASCII only, no spaces, so it survives an environment file unchanged.
pub fn nama_klaim_sah(nama: &str) -> bool {
    !nama.is_empty()
        && nama.len() <= PANJANG_MAKS_NAMA_KLAIM
        && nama.bytes().all(|b| b.is_ascii_graphic())
}

impl FromStr for AturanKlaim {
    type Err = AturanKlaimTidakValid;

    fn from_str(teks: &str) -> Result<Self, Self::Err> {
        let teks = teks.trim();
        let (klaim, sisa) = teks
            .split_once(char::is_whitespace)
            .ok_or(AturanKlaimTidakValid)?;
        let (operasi, nilai) = sisa
            .trim_start()
            .split_once(char::is_whitespace)
            .ok_or(AturanKlaimTidakValid)?;
        let operasi = match operasi {
            "contains" => OperasiKlaim::Contains,
            "equals" => OperasiKlaim::Equals,
            _ => return Err(AturanKlaimTidakValid),
        };
        let nilai = nilai.trim();
        if !nama_klaim_sah(klaim) || nilai.is_empty() || nilai.chars().any(char::is_control) {
            return Err(AturanKlaimTidakValid);
        }
        Ok(Self {
            klaim: klaim.to_owned(),
            operasi,
            nilai: nilai.to_owned(),
        })
    }
}

impl AturanKlaim {
    pub fn klaim(&self) -> &str {
        &self.klaim
    }

    /// Does the verified ID token's claim set satisfy the rule?
    pub fn terpenuhi(&self, klaim: &Map<String, Value>) -> bool {
        let Some(nilai) = klaim.get(&self.klaim) else {
            return false;
        };
        match (self.operasi, nilai) {
            (_, Value::String(s)) => *s == self.nilai,
            (OperasiKlaim::Contains, Value::Array(daftar)) => daftar
                .iter()
                .any(|v| v.as_str().is_some_and(|s| s == self.nilai)),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn aturan(teks: &str) -> AturanKlaim {
        teks.parse().expect("valid rule")
    }

    fn klaim(v: Value) -> Map<String, Value> {
        v.as_object().cloned().expect("object")
    }

    #[test]
    fn grammar_accepts_contains_and_equals_and_keeps_the_rest_as_value() {
        assert_eq!(aturan("amr contains otp").klaim(), "amr");
        assert_eq!(aturan("  acr   equals   aal2 ").klaim(), "acr");
        // The value is everything after the operator, so a URN with a colon works and so does a
        // value that holds a space.
        let r = aturan("acr equals urn:example:aal2 plus");
        assert!(r.terpenuhi(&klaim(json!({ "acr": "urn:example:aal2 plus" }))));
    }

    #[test]
    fn grammar_refuses_malformed_rules_without_echoing_them() {
        for salah in [
            "",
            "amr",
            "amr contains",
            "amr contains   ",
            "amr has otp",
            "amr = otp",
            "contains otp",
            "amr CONTAINS otp",
            "amr contains o\u{7}tp",
        ] {
            let e = salah.parse::<AturanKlaim>().unwrap_err();
            assert!(!e.to_string().contains("otp"), "{salah:?}");
        }
        let panjang = format!("{} equals x", "a".repeat(PANJANG_MAKS_NAMA_KLAIM + 1));
        assert!(panjang.parse::<AturanKlaim>().is_err());
    }

    #[test]
    fn contains_matches_a_list_element_or_a_string_claim_exactly() {
        let r = aturan("amr contains otp");
        assert!(r.terpenuhi(&klaim(json!({ "amr": ["pwd", "otp"] }))));
        assert!(!r.terpenuhi(&klaim(json!({ "amr": ["pwd"] }))));
        assert!(!r.terpenuhi(&klaim(json!({ "amr": ["OTP"] }))));
        assert!(!r.terpenuhi(&klaim(json!({ "amr": ["otpx"] }))));
        assert!(r.terpenuhi(&klaim(json!({ "amr": "otp" }))));
        // A space separated string is not split: that would be a guess about the IdP.
        assert!(!r.terpenuhi(&klaim(json!({ "amr": "pwd otp" }))));
    }

    #[test]
    fn equals_matches_a_string_only() {
        let r = aturan("acr equals aal2");
        assert!(r.terpenuhi(&klaim(json!({ "acr": "aal2" }))));
        assert!(!r.terpenuhi(&klaim(json!({ "acr": "aal1" }))));
        assert!(!r.terpenuhi(&klaim(json!({ "acr": ["aal2"] }))));
        assert!(!r.terpenuhi(&klaim(json!({ "acr": 2 }))));
    }

    #[test]
    fn a_missing_or_foreign_claim_never_proves_anything() {
        let r = aturan("amr contains otp");
        assert!(!r.terpenuhi(&klaim(json!({}))));
        assert!(!r.terpenuhi(&klaim(json!({ "amr": null }))));
        assert!(!r.terpenuhi(&klaim(json!({ "other": ["otp"] }))));
        assert!(!r.terpenuhi(&klaim(json!({ "amr": { "otp": true } }))));
    }

    #[test]
    fn only_rs256_and_es256_exist() {
        assert_eq!("RS256".parse(), Ok(AlgIdToken::Rs256));
        assert_eq!("ES256".parse(), Ok(AlgIdToken::Es256));
        for lain in ["none", "HS256", "rs256", "PS256", "EdDSA", ""] {
            assert!(lain.parse::<AlgIdToken>().is_err(), "{lain}");
        }
    }
}
