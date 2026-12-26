//! PEM text from an environment value (ADR-0013).
//!
//! A multi-line key does not survive an environment variable or an `--env-file` line, so the
//! value form is base64 of the PEM: `openssl genpkey -algorithm ed25519 | base64 | tr -d '\n'`.
//! A raw PEM is still accepted (Kubernetes secrets, `<NAME>_FILE`, a double-quoted value).
//! The `\n` escape is refused on purpose: the PEM decoders only strip whitespace, so a literal
//! backslash and `n` would surface later as an unreadable key with no hint about the cause.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use secrecy::SecretString;

const AWAL_PEM: &str = "-----BEGIN ";
const AKHIR_PEM: &str = "-----END ";

/// The value is neither a PEM block nor base64 of one. Carries nothing from the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GalatPem;

impl std::fmt::Display for GalatPem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not a PEM block and not base64 of a PEM block (no \\n escapes)")
    }
}

impl std::error::Error for GalatPem {}

/// A PEM block has a header and a footer, and holds only base64 and dashes between them, so a
/// backslash is an escape that will not decode.
fn bentuk_pem(teks: &str) -> bool {
    teks.starts_with(AWAL_PEM) && teks.contains(AKHIR_PEM) && !teks.contains('\\')
}

/// Turn a secret value into PEM text: a raw PEM passes through, base64 of a PEM is decoded.
/// Padding is optional and whitespace inside the base64 is ignored.
pub fn pem_dari_nilai(nilai: &str) -> Result<SecretString, GalatPem> {
    let teks = nilai.trim();
    if teks.starts_with(AWAL_PEM) {
        return if bentuk_pem(teks) {
            Ok(SecretString::from(teks.to_owned()))
        } else {
            Err(GalatPem)
        };
    }
    let padat: String = teks
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '=')
        .collect();
    let mentah = STANDARD_NO_PAD.decode(padat).map_err(|_| GalatPem)?;
    let pem = String::from_utf8(mentah).map_err(|_| GalatPem)?;
    let pem = pem.trim();
    if bentuk_pem(pem) {
        Ok(SecretString::from(pem.to_owned()))
    } else {
        Err(GalatPem)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD;
    use secrecy::ExposeSecret;

    // Fake key body. The label is split across literals so a secret scanner does not mistake the fixture
    // for a committed private key.
    const PEM: &str = concat!(
        "-----BEGIN ",
        "PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAK\n-----END ",
        "PRIVATE KEY-----"
    );

    fn bahan(nilai: &str) -> Result<String, GalatPem> {
        pem_dari_nilai(nilai).map(|s| s.expose_secret().to_owned())
    }

    #[test]
    fn base64_of_a_pem_is_decoded() {
        let b64 = STANDARD.encode(format!("{PEM}\n"));
        assert_eq!(bahan(&b64).unwrap(), PEM);
        // the generator's `tr -d '\n'` output, with a trailing newline from a file or an env line
        assert_eq!(bahan(&format!("{b64}\n")).unwrap(), PEM);
        // wrapped at 76 columns like plain `base64`, and unpadded
        let wrapped: Vec<String> = b64
            .as_bytes()
            .chunks(76)
            .map(|c| String::from_utf8(c.to_vec()).unwrap())
            .collect();
        assert_eq!(bahan(&wrapped.join("\n")).unwrap(), PEM);
        assert_eq!(bahan(b64.trim_end_matches('=')).unwrap(), PEM);
    }

    #[test]
    fn a_raw_pem_passes_through_with_its_line_breaks() {
        assert_eq!(bahan(PEM).unwrap(), PEM);
        assert_eq!(bahan(&format!("{PEM}\r\n")).unwrap(), PEM);
        assert_eq!(bahan(&format!("  {PEM}\n\n")).unwrap(), PEM);
    }

    #[test]
    fn backslash_n_escapes_are_refused_in_both_shapes() {
        let escaped = PEM.replace('\n', "\\n");
        assert_eq!(bahan(&escaped), Err(GalatPem));
        assert_eq!(bahan(&STANDARD.encode(&escaped)), Err(GalatPem));
    }

    #[test]
    fn broken_input_is_refused_without_echoing_it() {
        for nilai in [
            "",
            "   \n",
            "not base64 at all !!",
            "-----BEGIN PRIVATE KEY",
            &STANDARD.encode("hello, this is not a pem"),
            &STANDARD.encode([0xff, 0xfe, 0xfd, 0x00]),
        ] {
            let err = pem_dari_nilai(nilai).unwrap_err();
            let teks = err.to_string();
            assert!(!teks.contains("at all") && !teks.contains("hello"));
        }
    }
}
