//! Per-element input rules of a provider parameter (ADR-0002 D6, amendment
//! 2026-11-20).
//!
//! A provider parameter may carry one rule (`regex`, `enum`, `panjang`,
//! `format_tanggal`). The admin API validates the rule when the provider is
//! saved; this module compiles the stored rule once and applies it to the value
//! a client sends. The rule only ever sees a value that is present and
//! non-empty: an empty optional element is accepted without consulting it.
//!
//! The functions here are pure. A rule that cannot be compiled is a
//! [`GalatAturan`], and the caller must treat it as a configuration fault
//! (fail closed), never as "no rule".

use regex::Regex;

use crate::api::admin::RuleValidasi;
use crate::api::enums::RuleJenis;
use crate::api::problem::{CtxGalat, LocSegment, ValidationErrorItem};
use crate::downstream::pesan;

/// A stored rule that cannot be turned into a working check. The message names
/// the offending key only, never a value or a pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GalatAturan(pub String);

impl std::fmt::Display for GalatAturan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A regex that always matches the whole value. The stored pattern is wrapped
/// as `^(?:pola)$`, so `\d{16}` and `^\d{16}$` mean the same thing and an
/// unanchored pattern can never accept a value that merely contains a match.
#[derive(Debug, Clone)]
pub struct PolaRegex(Regex);

impl PolaRegex {
    /// Compiles the pattern on its own first, so a pattern that is only valid
    /// because of the wrapper (for example an unbalanced `)`) is refused.
    pub fn baru(pola: &str) -> Option<Self> {
        Regex::new(pola).ok()?;
        Regex::new(&format!("^(?:{pola})$")).ok().map(Self)
    }

    fn cocok(&self, nilai: &str) -> bool {
        self.0.is_match(nilai)
    }
}

// `Regex` has no `PartialEq`; two compiled patterns are the same rule when the
// wrapped source text is the same.
impl PartialEq for PolaRegex {
    fn eq(&self, other: &Self) -> bool {
        self.0.as_str() == other.0.as_str()
    }
}

impl Eq for PolaRegex {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Potongan {
    Tahun,
    Bulan,
    Hari,
    Literal(char),
}

/// A date layout written with `yyyy`, `MM` and `dd` (each exactly once, in any
/// order) and any non-alphanumeric separators, for example `yyyy-MM-dd` or
/// `dd/MM/yyyy`. Every part is fixed width and zero padded, and the date must
/// exist in the calendar (`31/02/2024` is refused).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatTanggal(Vec<Potongan>);

impl FormatTanggal {
    pub fn baru(format: &str) -> Option<Self> {
        let mut bagian = Vec::new();
        let mut huruf = String::new();
        for c in format.chars() {
            if c.is_ascii_alphabetic() {
                huruf.push(c);
                continue;
            }
            tutup_huruf(&mut huruf, &mut bagian)?;
            // A digit or a non-ASCII letter would be ambiguous next to the
            // fixed-width digit parts, so only punctuation separates them.
            if c.is_alphanumeric() {
                return None;
            }
            bagian.push(Potongan::Literal(c));
        }
        tutup_huruf(&mut huruf, &mut bagian)?;
        let jumlah = |p: Potongan| bagian.iter().filter(|x| **x == p).count();
        let tepat_satu = [Potongan::Tahun, Potongan::Bulan, Potongan::Hari]
            .into_iter()
            .all(|p| jumlah(p) == 1);
        tepat_satu.then_some(Self(bagian))
    }

    /// The layout as written (`dd/MM/yyyy`), rebuilt from its parts. Safe to
    /// show a client: it is configuration, never a submitted value.
    pub fn tata(&self) -> String {
        self.0
            .iter()
            .map(|p| match p {
                Potongan::Tahun => "yyyy".to_owned(),
                Potongan::Bulan => "MM".to_owned(),
                Potongan::Hari => "dd".to_owned(),
                Potongan::Literal(c) => c.to_string(),
            })
            .collect()
    }

    fn cocok(&self, nilai: &str) -> bool {
        let mut sisa = nilai.chars();
        let (mut tahun, mut bulan, mut hari) = (0u32, 0u32, 0u32);
        for p in &self.0 {
            match p {
                Potongan::Literal(c) => {
                    if sisa.next() != Some(*c) {
                        return false;
                    }
                }
                Potongan::Tahun => match angka(&mut sisa, 4) {
                    Some(n) => tahun = n,
                    None => return false,
                },
                Potongan::Bulan => match angka(&mut sisa, 2) {
                    Some(n) => bulan = n,
                    None => return false,
                },
                Potongan::Hari => match angka(&mut sisa, 2) {
                    Some(n) => hari = n,
                    None => return false,
                },
            }
        }
        sisa.next().is_none()
            && tahun >= 1
            && i32::try_from(tahun)
                .ok()
                .and_then(|t| chrono::NaiveDate::from_ymd_opt(t, bulan, hari))
                .is_some()
    }
}

/// Closes a run of letters in a layout. The run is split into groups of one
/// repeated letter (`yyyyMMdd` is `yyyy`, `MM`, `dd`); only `yyyy`, `MM` and
/// `dd` are tokens.
fn tutup_huruf(huruf: &mut String, bagian: &mut Vec<Potongan>) -> Option<()> {
    let mut sisa = huruf.as_str();
    while let Some(awal) = sisa.chars().next() {
        let lebar = sisa.chars().take_while(|c| *c == awal).count();
        let (grup, rest) = sisa.split_at(lebar);
        bagian.push(match grup {
            "yyyy" => Potongan::Tahun,
            "MM" => Potongan::Bulan,
            "dd" => Potongan::Hari,
            _ => return None,
        });
        sisa = rest;
    }
    huruf.clear();
    Some(())
}

/// Exactly `lebar` ASCII digits from the front of `sisa`.
fn angka(sisa: &mut std::str::Chars<'_>, lebar: usize) -> Option<u32> {
    let mut n = 0u32;
    for _ in 0..lebar {
        n = n * 10 + sisa.next()?.to_digit(10)?;
    }
    Some(n)
}

/// The check a rule performs.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Jenis {
    Regex(PolaRegex),
    Enum(Vec<String>),
    Panjang {
        min: Option<usize>,
        maks: Option<usize>,
    },
    Tanggal(FormatTanggal),
}

/// A compiled rule of one input element, with the optional message an admin
/// configured for its violations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AturanInput {
    jenis: Jenis,
    pesan: Option<String>,
}

/// Why a present value broke its rule. `AturanInput::galat` turns it into the
/// `type`, `msg` and `ctx` of the 422 item; the numbers are the bound crossed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pelanggaran {
    /// Regex or date layout not matched.
    Format,
    /// Value is not one of the allowed values.
    NilaiTidakDiizinkan,
    TerlaluPendek(usize),
    TerlaluPanjang(usize),
}

impl Pelanggaran {}

impl AturanInput {
    /// Compiles the stored rule of parameter `nama`.
    pub fn dari_rule(nama: &str, rule: &RuleValidasi) -> Result<Self, GalatAturan> {
        let galat = |kunci: &str| GalatAturan(format!("parameter {nama}: rule {kunci} tidak sah"));
        let jenis = match rule.jenis {
            RuleJenis::Regex => {
                let pola = rule.pola.as_deref().ok_or_else(|| galat("pola"))?;
                PolaRegex::baru(pola)
                    .map(Jenis::Regex)
                    .ok_or_else(|| galat("pola"))
            }
            RuleJenis::Enum => match rule.nilai_diizinkan.as_ref() {
                Some(v) if !v.is_empty() => Ok(Jenis::Enum(v.clone())),
                _ => Err(galat("nilai_diizinkan")),
            },
            RuleJenis::Panjang => {
                let batas = |v: Option<i64>, kunci: &str| {
                    v.map(|n| usize::try_from(n).map_err(|_| galat(kunci)))
                        .transpose()
                };
                let min = batas(rule.panjang_min, "panjang_min")?;
                let maks = batas(rule.panjang_maks, "panjang_maks")?;
                if min.is_none() && maks.is_none() {
                    return Err(galat("panjang_min"));
                }
                if let (Some(a), Some(b)) = (min, maks)
                    && b < a
                {
                    return Err(galat("panjang_maks"));
                }
                Ok(Jenis::Panjang { min, maks })
            }
            RuleJenis::FormatTanggal => {
                let format = rule
                    .format_tanggal
                    .as_deref()
                    .ok_or_else(|| galat("format_tanggal"))?;
                FormatTanggal::baru(format)
                    .map(Jenis::Tanggal)
                    .ok_or_else(|| galat("format_tanggal"))
            }
        }?;
        Ok(Self {
            jenis,
            pesan: rule.pesan.clone(),
        })
    }

    /// The 422 item of a violation by `field`. `msg` is the administrator's own
    /// text when the rule has one, otherwise a default per rule kind; neither
    /// contains the submitted value, and a default never contains a regex
    /// pattern. `ctx` carries only configuration (bound, allowed values, date
    /// layout).
    pub fn galat(
        &self,
        loc: Vec<LocSegment>,
        field: &str,
        langgar: Pelanggaran,
    ) -> ValidationErrorItem {
        let satu = |k: &str, v: serde_json::Value| {
            let mut m = CtxGalat::new();
            m.insert(k.to_owned(), v);
            Some(m)
        };
        let (tipe, ctx) = match (&self.jenis, langgar) {
            (Jenis::Tanggal(f), Pelanggaran::Format) => {
                ("date_format", satu("format", serde_json::json!(f.tata())))
            }
            (Jenis::Enum(v), Pelanggaran::NilaiTidakDiizinkan) => {
                ("enum", satu("expected", serde_json::json!(v)))
            }
            (_, Pelanggaran::Format | Pelanggaran::NilaiTidakDiizinkan) => {
                ("string_pattern_mismatch", None)
            }
            (_, Pelanggaran::TerlaluPendek(n)) => {
                ("string_too_short", satu("min_length", serde_json::json!(n)))
            }
            (_, Pelanggaran::TerlaluPanjang(n)) => {
                ("string_too_long", satu("max_length", serde_json::json!(n)))
            }
        };
        ValidationErrorItem::baru(loc, tipe, self.pesan(field, langgar), ctx)
    }

    /// The message of a violation by `field`: the admin's own text when one is
    /// configured, otherwise a default per rule kind.
    fn pesan(&self, field: &str, langgar: Pelanggaran) -> String {
        if let Some(p) = &self.pesan {
            return p.clone();
        }
        match (&self.jenis, langgar) {
            (Jenis::Tanggal(f), Pelanggaran::Format) => pesan::tanggal(field, &f.tata()),
            (Jenis::Enum(v), Pelanggaran::NilaiTidakDiizinkan) => {
                pesan::nilai_tidak_diizinkan(field, v)
            }
            (_, Pelanggaran::Format | Pelanggaran::NilaiTidakDiizinkan) => pesan::format(field),
            (_, Pelanggaran::TerlaluPendek(n)) => pesan::terlalu_pendek(field, n),
            (_, Pelanggaran::TerlaluPanjang(n)) => pesan::terlalu_panjang(field, n),
        }
    }

    /// Checks a present, non-empty value. `nilai` is the text that would be
    /// rendered into the provider request.
    pub fn periksa(&self, nilai: &str) -> Result<(), Pelanggaran> {
        match &self.jenis {
            Jenis::Regex(r) if !r.cocok(nilai) => Err(Pelanggaran::Format),
            Jenis::Enum(v) if !v.iter().any(|d| d == nilai) => {
                Err(Pelanggaran::NilaiTidakDiizinkan)
            }
            Jenis::Panjang { min, maks } => {
                let panjang = nilai.chars().count();
                match (min, maks) {
                    (Some(min), _) if panjang < *min => Err(Pelanggaran::TerlaluPendek(*min)),
                    (_, Some(maks)) if panjang > *maks => Err(Pelanggaran::TerlaluPanjang(*maks)),
                    _ => Ok(()),
                }
            }
            Jenis::Tanggal(f) if !f.cocok(nilai) => Err(Pelanggaran::Format),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(jenis: RuleJenis) -> RuleValidasi {
        RuleValidasi {
            jenis,
            pola: None,
            nilai_diizinkan: None,
            panjang_min: None,
            panjang_maks: None,
            format_tanggal: None,
            pesan: None,
        }
    }

    fn regex(pola: &str) -> AturanInput {
        let mut r = rule(RuleJenis::Regex);
        r.pola = Some(pola.to_owned());
        AturanInput::dari_rule("X", &r).unwrap()
    }

    fn tanggal(format: &str) -> Result<AturanInput, GalatAturan> {
        let mut r = rule(RuleJenis::FormatTanggal);
        r.format_tanggal = Some(format.to_owned());
        AturanInput::dari_rule("X", &r)
    }

    #[test]
    fn regex_selalu_cocok_penuh_walau_pola_tanpa_jangkar() {
        for pola in [r"\d{16}", r"^\d{16}$"] {
            let a = regex(pola);
            assert_eq!(a.periksa("1234567890123456"), Ok(()), "{pola}");
            assert_eq!(a.periksa("x1234567890123456"), Err(Pelanggaran::Format));
            assert_eq!(a.periksa("1234567890123456x"), Err(Pelanggaran::Format));
            assert_eq!(a.periksa("1234567890123456\n"), Err(Pelanggaran::Format));
        }
        // Alternasi tetap dibatasi seluruhnya, bukan hanya cabang pertama.
        let a = regex("ya|tidak");
        assert_eq!(a.periksa("ya"), Ok(()));
        assert_eq!(a.periksa("tidak"), Ok(()));
        assert_eq!(a.periksa("yatidak"), Err(Pelanggaran::Format));
    }

    #[test]
    fn regex_yang_tidak_sah_sendirian_ditolak() {
        for pola in ["(", "a)(b", "[a-", r"\"] {
            let mut r = rule(RuleJenis::Regex);
            r.pola = Some(pola.to_owned());
            assert!(AturanInput::dari_rule("X", &r).is_err(), "{pola}");
        }
        assert!(AturanInput::dari_rule("X", &rule(RuleJenis::Regex)).is_err());
    }

    #[test]
    fn enum_cocok_persis() {
        let mut r = rule(RuleJenis::Enum);
        r.nilai_diizinkan = Some(vec!["L".to_owned(), "P".to_owned()]);
        let a = AturanInput::dari_rule("X", &r).unwrap();
        assert_eq!(a.periksa("L"), Ok(()));
        assert_eq!(a.periksa("l"), Err(Pelanggaran::NilaiTidakDiizinkan));
        assert_eq!(a.periksa("L "), Err(Pelanggaran::NilaiTidakDiizinkan));
        assert_eq!(a.periksa("LP"), Err(Pelanggaran::NilaiTidakDiizinkan));
        r.nilai_diizinkan = Some(Vec::new());
        assert!(AturanInput::dari_rule("X", &r).is_err());
    }

    #[test]
    fn panjang_dihitung_dalam_karakter_dan_melaporkan_batas() {
        let mut r = rule(RuleJenis::Panjang);
        r.panjang_min = Some(2);
        r.panjang_maks = Some(4);
        let a = AturanInput::dari_rule("X", &r).unwrap();
        assert_eq!(a.periksa("ab"), Ok(()));
        assert_eq!(a.periksa("abcd"), Ok(()));
        assert_eq!(a.periksa("a"), Err(Pelanggaran::TerlaluPendek(2)));
        assert_eq!(a.periksa("abcde"), Err(Pelanggaran::TerlaluPanjang(4)));
        // Empat karakter, delapan byte.
        assert_eq!(a.periksa("éééé"), Ok(()));
        let galat = a.galat(
            vec!["input".into(), "X".into()],
            "X",
            Pelanggaran::TerlaluPanjang(4),
        );
        assert_eq!(galat.tipe, "string_too_long");
        assert_eq!(
            galat.ctx.map(serde_json::Value::Object),
            Some(serde_json::json!({"max_length": 4}))
        );

        r.panjang_min = Some(5);
        assert!(AturanInput::dari_rule("X", &r).is_err(), "maks < min");
        r.panjang_min = Some(-1);
        assert!(AturanInput::dari_rule("X", &r).is_err(), "negatif");
        r.panjang_min = None;
        r.panjang_maks = None;
        assert!(AturanInput::dari_rule("X", &r).is_err(), "tanpa batas");
    }

    #[test]
    fn tanggal_mengikuti_format_dan_kalender() {
        let a = tanggal("yyyy-MM-dd").unwrap();
        assert_eq!(a.periksa("2024-02-29"), Ok(()));
        for salah in [
            "2023-02-29",
            "2024-02-30",
            "2024-13-01",
            "2024-00-10",
            "2024-1-05",
            "24-01-05",
            "2024/01/05",
            "2024-01-05 ",
            "2024-01-051",
            "0000-01-01",
            "２０２４-01-05",
            "",
        ] {
            assert_eq!(a.periksa(salah), Err(Pelanggaran::Format), "{salah:?}");
        }
        let b = tanggal("dd/MM/yyyy").unwrap();
        assert_eq!(b.periksa("31/12/1999"), Ok(()));
        assert_eq!(b.periksa("31/02/2024"), Err(Pelanggaran::Format));
        assert_eq!(b.periksa("1999-12-31"), Err(Pelanggaran::Format));
        assert_eq!(tanggal("dd.MM.yyyy").unwrap().periksa("05.01.2024"), Ok(()));
        assert_eq!(tanggal("yyyyMMdd").unwrap().periksa("20240105"), Ok(()));
    }

    #[test]
    fn format_tanggal_di_luar_himpunan_tertutup_ditolak() {
        for salah in [
            "",
            "yyyy-MM",
            "yyyy-MM-dd-dd",
            "yy-MM-dd",
            "yyyy-MMM-dd",
            "yyyy-MM-dd HH:mm",
            "yyyy-MM-dd'T'",
            "yyyy-0-MM-dd",
        ] {
            assert!(tanggal(salah).is_err(), "{salah:?}");
        }
        let mut r = rule(RuleJenis::FormatTanggal);
        r.format_tanggal = None;
        assert!(AturanInput::dari_rule("X", &r).is_err());
    }

    #[test]
    fn galat_aturan_tidak_memuat_pola_atau_nilai() {
        let mut r = rule(RuleJenis::Regex);
        r.pola = Some("rahasia-sintetis(".to_owned());
        let e = AturanInput::dari_rule("NIK", &r).unwrap_err();
        assert!(!e.to_string().contains("rahasia-sintetis"), "{e}");
        assert!(e.to_string().contains("NIK"));
    }

    #[test]
    fn pesan_bawaan_per_jenis_dan_pesan_admin_menggantikannya() {
        let a = regex(r"\d{16}");
        let p = a.periksa("abc").unwrap_err();
        assert_eq!(a.pesan("NIK", p), "NIK does not match the required format");

        let a = tanggal("dd/MM/yyyy").unwrap();
        let p = a.periksa("2024-01-01").unwrap_err();
        assert_eq!(
            a.pesan("TGL_LHR", p),
            "TGL_LHR must be a date in format dd/MM/yyyy"
        );

        let mut r = rule(RuleJenis::Enum);
        r.nilai_diizinkan = Some(vec!["L".to_owned(), "P".to_owned()]);
        let a = AturanInput::dari_rule("JK", &r).unwrap();
        let p = a.periksa("X").unwrap_err();
        assert_eq!(a.pesan("JK", p), "JK must be one of: L, P");

        let mut r = rule(RuleJenis::Panjang);
        r.panjang_min = Some(3);
        r.pesan = Some("Nama terlalu pendek".to_owned());
        let a = AturanInput::dari_rule("NAMA", &r).unwrap();
        let p = a.periksa("ab").unwrap_err();
        assert_eq!(a.pesan("NAMA", p), "Nama terlalu pendek");
        r.pesan = None;
        let a = AturanInput::dari_rule("NAMA", &r).unwrap();
        let p = a.periksa("ab").unwrap_err();
        assert_eq!(a.pesan("NAMA", p), "NAMA must be at least 3 characters");
    }
}
