//! Default `message` of each item of a downstream 422 `errors` array (owner
//! decision 2026-11-20).
//!
//! Every message is short English text built from the field name, the code and
//! contract configuration only (a bound, an allowed-value list, a date layout).
//! A message never contains a submitted value, and never a regex pattern: the
//! NIK and every other input is personal data. Field names reach these
//! functions only after the `^[A-Za-z0-9_]{1,64}$` gate of the collector.

/// At most this many allowed values are listed; the rest are counted.
const NILAI_MAKS: usize = 20;

/// `{field} is required`.
pub fn wajib(field: &str) -> String {
    format!("{field} is required")
}

/// `{field} must be a string`, by the contract type of the element.
pub fn tipe_salah(field: &str, tipe: &str) -> String {
    let jenis = match tipe {
        "number" | "integer" => "a number",
        "boolean" => "a boolean",
        "object" => "an object",
        _ => "a string",
    };
    format!("{field} must be {jenis}")
}

/// Pydantic-style `type` of a wrong JSON type, by the contract type.
pub fn tipe_json(tipe: &str) -> &'static str {
    match tipe {
        "number" => "float_type",
        "integer" => "int_type",
        "boolean" => "bool_type",
        "object" => "dict_type",
        _ => "string_type",
    }
}

/// An unknown element of the `input` object.
pub fn input_tak_dikenal(field: &str) -> String {
    format!("{field} is not an input element of this endpoint")
}

/// An unknown field of the `metadata` object.
pub fn metadata_tak_dikenal(field: &str) -> String {
    format!("{field} is not a metadata field of this endpoint")
}

/// An unknown member of the request body envelope.
pub fn body_tak_dikenal(field: &str) -> String {
    format!("{field} is not a member of the request body")
}

/// `{field} must be one of: A, B`. The values are endpoint or provider
/// configuration, not personal data. A long list is cut and counted.
pub fn nilai_tidak_diizinkan(field: &str, diizinkan: &[String]) -> String {
    let tampil = diizinkan
        .iter()
        .take(NILAI_MAKS)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    match diizinkan.len().checked_sub(NILAI_MAKS) {
        Some(sisa) if sisa > 0 => format!("{field} must be one of: {tampil}, and {sisa} more"),
        _ => format!("{field} must be one of: {tampil}"),
    }
}

/// A regex rule that did not match. The pattern itself is not shown.
pub fn format(field: &str) -> String {
    format!("{field} does not match the required format")
}

/// A date layout rule that did not match, with the layout (`dd/MM/yyyy`).
pub fn tanggal(field: &str, tata: &str) -> String {
    format!("{field} must be a date in format {tata}")
}

fn karakter(n: usize) -> String {
    if n == 1 {
        "1 character".to_owned()
    } else {
        format!("{n} characters")
    }
}

/// `{field} must be at least N characters`.
pub fn terlalu_pendek(field: &str, n: usize) -> String {
    format!("{field} must be at least {}", karakter(n))
}

/// `{field} must be at most N characters`.
pub fn terlalu_panjang(field: &str, n: usize) -> String {
    format!("{field} must be at most {}", karakter(n))
}

/// The `Client-Reference` header is longer than its column or not plain text.
pub fn referensi_client(batas: usize) -> String {
    format!(
        "Client-Reference must be visible ASCII text of at most {}",
        karakter(batas)
    )
}

/// A body that the generic rejection mapper could not name safely
/// (`body`/`format`).
pub fn body_format() -> String {
    "The request body is not in the expected format".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_messages_per_code() {
        assert_eq!(wajib("NIK"), "NIK is required");
        assert_eq!(tipe_salah("NIK", "string"), "NIK must be a string");
        assert_eq!(tipe_salah("JUMLAH", "number"), "JUMLAH must be a number");
        assert_eq!(tipe_salah("input", "object"), "input must be an object");
        assert_eq!(
            input_tak_dikenal("AGAMA"),
            "AGAMA is not an input element of this endpoint"
        );
        assert_eq!(
            metadata_tak_dikenal("status"),
            "status is not a metadata field of this endpoint"
        );
        assert_eq!(format("NIK"), "NIK does not match the required format");
        assert_eq!(
            tanggal("TGL_LHR", "dd/MM/yyyy"),
            "TGL_LHR must be a date in format dd/MM/yyyy"
        );
        assert_eq!(
            terlalu_pendek("NAMA_LGKP", 3),
            "NAMA_LGKP must be at least 3 characters"
        );
        assert_eq!(
            terlalu_panjang("NAMA_LGKP", 1),
            "NAMA_LGKP must be at most 1 character"
        );
        assert_eq!(
            nilai_tidak_diizinkan(
                "JENIS_KLMIN",
                &["LAKI-LAKI".to_owned(), "PEREMPUAN".to_owned()]
            ),
            "JENIS_KLMIN must be one of: LAKI-LAKI, PEREMPUAN"
        );
    }

    #[test]
    fn long_allowed_list_is_cut_and_counted() {
        let semua: Vec<String> = (0..23).map(|i| format!("V{i}")).collect();
        let pesan = nilai_tidak_diizinkan("X", &semua);
        assert!(pesan.ends_with("V19, and 3 more"), "{pesan}");
        assert!(!pesan.contains("V20"), "{pesan}");
    }
}
