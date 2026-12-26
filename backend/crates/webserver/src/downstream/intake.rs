//! Intake validation shared by both submit paths (ADR-0001 rev 15 section 4.1,
//! ADR-0002 rev 5 D6; SHAA-198 part 2).
//!
//! This module only decides what the body *is*. It never touches the database,
//! Redis or the clock, so every rule here is a pure function and unit testable.
//! The order it enforces is the order the flow diagram requires:
//!
//! 1. the body must be JSON with no duplicated key (400 `validasi_gagal`);
//! 2. `input` keys must be exactly the endpoint contract's input fields, and
//!    `metadata` keys exactly its metadata fields (422, before any quota check).
//!    A required input field must be present and non-empty; an optional one may
//!    be missing, null or empty, and a present non-empty value must satisfy the
//!    rule of its provider parameter (`aturan`, ADR-0002 D6 amendment
//!    2026-11-20);
//! 3. `Idempotency-Key` is refused on the sync path (400) and normalised on the
//!    async path.
//!
//! Rejecting before the quota decision is what keeps a malformed body from
//! spending the pool's daily allowance (ADR-0002 D6, contract v0.7.0 section 11
//! point 29).

use std::collections::BTreeMap;

use poolrouter_adapter_provider::dokumen::sebagai_teks;
use serde::Deserialize;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use crate::api::problem::{CtxGalat, LocSegment, ValidationErrorItem, WithheldNameCount};
use crate::downstream::aturan::AturanInput;
use crate::downstream::pesan;

/// A field name is echoed back only when it looks like a contract name.
/// Anything else is withheld and counted (docs/masalah.md `validasi_gagal`).
const NAMA_SAH_MIN: usize = 1;
const NAMA_SAH_MAKS: usize = 64;

/// `Idempotency-Key` is at most 128 ASCII characters (ADR-0001 section 4.1).
pub const IDEMPOTENCY_KEY_MAKS: usize = 128;

/// Why a body was refused. Each variant maps to one problem body.
///
/// `PartialEq` without `Eq`: the payload carries `ValidationErrorItem`, whose
/// `batas` is an `f64`.
#[derive(Debug, Clone, PartialEq)]
pub enum TolakIntake {
    /// 400: the bytes are not JSON, or a key appears twice in one object.
    BodyTidakSah(&'static str),
    /// 422 `validasi_gagal`: `input` does not match the endpoint contract.
    InputTidakValid {
        errors: Vec<ValidationErrorItem>,
        jumlah_nama_tidak_cocok: Option<WithheldNameCount>,
    },
    /// 422 `metadata_tidak_valid`: `metadata` does not match the contract.
    MetadataTidakValid {
        errors: Vec<ValidationErrorItem>,
        jumlah_nama_tidak_cocok: Option<WithheldNameCount>,
    },
    /// 400 `idempotency_key_tidak_didukung`: header sent to the sync path.
    IdempotencyKeyTidakDidukung,
    /// 422 `idempotency_key_konflik`: same key, different fingerprint.
    IdempotencyKeyKonflik,
    /// 400 `validasi_gagal`: the header itself breaks the format rule.
    IdempotencyKeyTidakSah,
}

/// One input field of the endpoint contract, as intake needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldInputKontrak {
    pub nama: String,
    /// Contract type of the element (`string`, `number`, `integer`, `boolean`).
    pub tipe: String,
    pub wajib: bool,
    /// Rule of the provider parameter of the same name, already compiled.
    /// Applied only to a present, non-empty value.
    pub aturan: Option<AturanInput>,
}

/// One metadata field of the endpoint contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldMetadataKontrak {
    pub nama_field: String,
    pub wajib: bool,
    pub nilai_diizinkan: Option<Vec<String>>,
}

/// The endpoint contract, reduced to what intake checks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KontrakIntake {
    pub field_input: Vec<FieldInputKontrak>,
    pub field_metadata: Vec<FieldMetadataKontrak>,
}

/// A field name is safe to echo only if it matches `^[A-Za-z0-9_]{1,64}$`.
fn nama_sah(nama: &str) -> bool {
    (NAMA_SAH_MIN..=NAMA_SAH_MAKS).contains(&nama.len())
        && nama.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Collects at most one error per field and counts the names that must be
/// withheld instead of echoed.
#[derive(Debug)]
struct Pengumpul {
    /// First `loc` segment: `input` or `metadata`.
    bagian: &'static str,
    errors: Vec<ValidationErrorItem>,
    tidak_cocok: u32,
}

impl Pengumpul {
    fn baru(bagian: &'static str) -> Self {
        Self {
            bagian,
            errors: Vec::new(),
            tidak_cocok: 0,
        }
    }

    fn tolak(&mut self, nama: &str, tipe: &str, msg: String) {
        self.tolak_dengan(nama, |loc| ValidationErrorItem::baru(loc, tipe, msg, None));
    }

    /// Adds the item `bikin` builds for `[bagian, nama]`, or only counts the
    /// name when it is not safe to echo.
    fn tolak_dengan(
        &mut self,
        nama: &str,
        bikin: impl FnOnce(Vec<LocSegment>) -> ValidationErrorItem,
    ) {
        if nama_sah(nama) {
            self.errors
                .push(bikin(vec![self.bagian.into(), nama.into()]));
        } else {
            self.tidak_cocok = self.tidak_cocok.saturating_add(1);
        }
    }

    fn kosong(&self) -> bool {
        self.errors.is_empty() && self.tidak_cocok == 0
    }

    /// `WithheldNameCount` is never zero on the wire, so a zero count is
    /// reported as absent.
    fn jumlah(&self) -> Option<WithheldNameCount> {
        WithheldNameCount::try_from(self.tidak_cocok).ok()
    }

    /// Consumes the collector into the two halves a rejection carries. Both
    /// leave together because the count has to be read before `errors` is moved
    /// out of `self`.
    fn selesai(self) -> (Vec<ValidationErrorItem>, Option<WithheldNameCount>) {
        let jumlah = self.jumlah();
        (self.errors, jumlah)
    }
}

/// Recursive JSON reader that refuses a duplicated key in any object. Plain
/// `serde_json::Value` silently keeps the last one, which would let a client
/// smuggle `{"NIK": "1", "NIK": "2"}` past validation.
struct TanpaGanda(Value);

impl<'de> Deserialize<'de> for TanpaGanda {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(PembacaGanda).map(Self)
    }
}

struct PembacaGanda;

impl<'de> Visitor<'de> for PembacaGanda {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("sebuah nilai JSON tanpa kunci ganda")
    }

    fn visit_bool<E: de::Error>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Value, E> {
        Ok(Value::Number(v.into()))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Value, E> {
        Ok(Value::Number(v.into()))
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Value, E> {
        serde_json::Number::from_f64(v).map_or_else(
            || Err(E::custom("angka bukan bilangan hingga")),
            |n| Ok(Value::Number(n)),
        )
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_owned()))
    }

    fn visit_string<E: de::Error>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }

    fn visit_none<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_some<D: serde::Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        TanpaGanda::deserialize(d).map(|t| t.0)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(TanpaGanda(v)) = seq.next_element()? {
            out.push(v);
        }
        Ok(Value::Array(out))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(kunci) = map.next_key::<String>()? {
            let TanpaGanda(nilai) = map.next_value()?;
            if out.insert(kunci.clone(), nilai).is_some() {
                return Err(de::Error::custom(format!("kunci ganda: {kunci}")));
            }
        }
        Ok(Value::Object(out))
    }
}

/// Parses a submit body, refusing duplicated keys anywhere in the tree.
pub fn baca_body(bytes: &[u8]) -> Result<Value, TolakIntake> {
    serde_json::from_slice::<TanpaGanda>(bytes)
        .map(|t| t.0)
        .map_err(|_| {
            TolakIntake::BodyTidakSah("The body is not valid JSON or contains a duplicated key.")
        })
}

/// Checks `input` against the endpoint contract. Unknown keys are refused
/// rather than ignored (D6): `TRESHOLD`, `USER_ID`, `PASSWORD`, `IP_USER` and
/// `transactionId` are not contract fields, so they are `field_tak_dikenal`,
/// never a value-below-minimum error.
pub fn validasi_input(input: &Value, kontrak: &[FieldInputKontrak]) -> Result<(), TolakIntake> {
    let objek = input.as_object().ok_or(TolakIntake::InputTidakValid {
        errors: vec![ValidationErrorItem::baru(
            vec!["input".into()],
            "dict_type",
            pesan::tipe_salah("input", "object"),
            None,
        )],
        jumlah_nama_tidak_cocok: None,
    })?;

    let mut p = Pengumpul::baru("input");

    for nama in objek.keys() {
        if !kontrak.iter().any(|f| &f.nama == nama) {
            p.tolak(nama, "extra_forbidden", pesan::input_tak_dikenal(nama));
        }
    }

    for field in kontrak {
        let wajib = || pesan::wajib(&field.nama);
        match objek.get(&field.nama) {
            None => {
                if field.wajib {
                    p.tolak(&field.nama, "missing", wajib());
                }
            }
            Some(Value::Null) => {
                if field.wajib {
                    p.tolak(&field.nama, "missing", wajib());
                }
            }
            Some(v) if field.wajib && kosong(v) => p.tolak(&field.nama, "missing", wajib()),
            Some(v) => {
                if !tipe_cocok(v, &field.tipe) {
                    p.tolak(
                        &field.nama,
                        pesan::tipe_json(&field.tipe),
                        pesan::tipe_salah(&field.nama, &field.tipe),
                    );
                } else if let Some(aturan) = field.aturan.as_ref().filter(|_| !kosong(v))
                    && let Err(langgar) = aturan.periksa(&sebagai_teks(v))
                {
                    p.tolak_dengan(&field.nama, |loc| aturan.galat(loc, &field.nama, langgar));
                }
            }
        }
    }

    if p.kosong() {
        Ok(())
    } else {
        let (errors, jumlah_nama_tidak_cocok) = p.selesai();
        Err(TolakIntake::InputTidakValid {
            errors,
            jumlah_nama_tidak_cocok,
        })
    }
}

/// Checks `metadata` against the contract's metadata fields, including the
/// closed value list of a bounded field.
pub fn validasi_metadata(
    metadata: &Value,
    kontrak: &[FieldMetadataKontrak],
) -> Result<(), TolakIntake> {
    let objek = metadata
        .as_object()
        .ok_or(TolakIntake::MetadataTidakValid {
            errors: vec![ValidationErrorItem::baru(
                vec!["metadata".into()],
                "dict_type",
                pesan::tipe_salah("metadata", "object"),
                None,
            )],
            jumlah_nama_tidak_cocok: None,
        })?;

    let mut p = Pengumpul::baru("metadata");

    for nama in objek.keys() {
        if !kontrak.iter().any(|f| &f.nama_field == nama) {
            p.tolak(nama, "extra_forbidden", pesan::metadata_tak_dikenal(nama));
        }
    }

    for field in kontrak {
        let wajib = || pesan::wajib(&field.nama_field);
        match objek.get(&field.nama_field) {
            None => {
                if field.wajib {
                    p.tolak(&field.nama_field, "missing", wajib());
                }
            }
            Some(Value::Null) => {
                if field.wajib {
                    p.tolak(&field.nama_field, "missing", wajib());
                }
            }
            Some(v) => {
                if let Some(diizinkan) = &field.nilai_diizinkan {
                    let cocok = v.as_str().is_some_and(|s| diizinkan.iter().any(|d| d == s));
                    if !cocok {
                        p.tolak_dengan(&field.nama_field, |loc| {
                            let mut ctx = CtxGalat::new();
                            ctx.insert("expected".to_owned(), serde_json::json!(diizinkan));
                            ValidationErrorItem::baru(
                                loc,
                                "enum",
                                pesan::nilai_tidak_diizinkan(&field.nama_field, diizinkan),
                                Some(ctx),
                            )
                        });
                    }
                }
            }
        }
    }

    if p.kosong() {
        Ok(())
    } else {
        let (errors, jumlah_nama_tidak_cocok) = p.selesai();
        Err(TolakIntake::MetadataTidakValid {
            errors,
            jumlah_nama_tidak_cocok,
        })
    }
}

/// A required string must not be blank; other types only have to be present.
fn kosong(v: &Value) -> bool {
    match v {
        Value::String(s) => s.trim().is_empty(),
        Value::Null => true,
        _ => false,
    }
}

/// Logical type check. `string` accepts only JSON scalars (strings, numbers,
/// booleans, null), never arrays or objects. Providers express numeric
/// identifiers as strings; per-field rules do the real work. `number`/`boolean`
/// stay strict.
fn tipe_cocok(v: &Value, tipe: &str) -> bool {
    match tipe {
        "number" | "integer" => v.is_number(),
        "boolean" => v.is_boolean(),
        "string" => !v.is_object() && !v.is_array(),
        _ => true,
    }
}

/// An accepted `Idempotency-Key`, normalised once so the column and the
/// uniqueness index always see the same bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdempotencyKey(String);

impl IdempotencyKey {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Reads the header for a path. The sync path has no idempotency, so a header
/// there is `idempotency_key_tidak_didukung` (400) and never silently ignored.
pub fn baca_idempotency_key(
    header: Option<&str>,
    asinkron: bool,
) -> Result<Option<IdempotencyKey>, TolakIntake> {
    let Some(raw) = header else {
        return Ok(None);
    };
    if !asinkron {
        return Err(TolakIntake::IdempotencyKeyTidakDidukung);
    }
    let terpotong = raw.trim();
    if terpotong.is_empty()
        || terpotong.len() > IDEMPOTENCY_KEY_MAKS
        // Sama dengan CHECK kolom `request.idempotency_key` (`^[\x21-\x7e]+$`):
        // spasi di tengah ditolak di sini, bukan oleh database setelah kuota.
        || !terpotong.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(TolakIntake::IdempotencyKeyTidakSah);
    }
    Ok(Some(IdempotencyKey(terpotong.to_owned())))
}

/// The canonical bytes a fingerprint is taken over: the endpoint plus the body
/// with object keys sorted, so key order never changes the result.
pub fn kanonik_idempoten(endpoint_id: uuid::Uuid, body: &Value) -> String {
    let mut kanonik = String::new();
    kanonik.push_str(&endpoint_id.to_string());
    kanonik.push('\n');
    tulis_kanonik(body, &mut kanonik);
    kanonik
}

/// The stored fingerprint: HMAC-SHA256 over the canonical form (ADR-0001
/// section 4.1). A bare hash is not used because a 16-digit NIK is structured
/// and easy to guess back from a digest; the key makes that infeasible.
pub fn sidik_idempoten(kunci: &[u8], endpoint_id: uuid::Uuid, body: &Value) -> String {
    use aws_lc_rs::hmac;

    let tag = hmac::sign(
        &hmac::Key::new(hmac::HMAC_SHA256, kunci),
        kanonik_idempoten(endpoint_id, body).as_bytes(),
    );
    tag.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

fn tulis_kanonik(v: &Value, out: &mut String) {
    match v {
        Value::Object(m) => {
            let urut: BTreeMap<&String, &Value> = m.iter().collect();
            out.push('{');
            for (i, (k, v)) in urut.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).unwrap_or_default());
                out.push(':');
                tulis_kanonik(v, out);
            }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, v) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                tulis_kanonik(v, out);
            }
            out.push(']');
        }
        lain => out.push_str(&lain.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input_kontrak() -> Vec<FieldInputKontrak> {
        vec![
            FieldInputKontrak {
                nama: "NIK".to_owned(),
                tipe: "string".to_owned(),
                wajib: true,
                aturan: None,
            },
            FieldInputKontrak {
                nama: "NAMA_LGKAP".to_owned(),
                tipe: "string".to_owned(),
                wajib: true,
                aturan: None,
            },
        ]
    }

    #[test]
    fn body_dengan_kunci_ganda_ditolak_400() {
        let galat = baca_body(br#"{"input": {"NIK": "1", "NIK": "2"}}"#).unwrap_err();
        assert!(matches!(galat, TolakIntake::BodyTidakSah(_)));
    }

    #[test]
    fn kunci_ganda_di_kedalaman_mana_pun_ditolak() {
        let galat = baca_body(br#"{"input": {"NIK": "1"}, "metadata": {"a": {"b": 1, "b": 2}}}"#)
            .unwrap_err();
        assert!(matches!(galat, TolakIntake::BodyTidakSah(_)));
    }

    #[test]
    fn body_sah_terbaca_sebagai_json_biasa() {
        let v = baca_body(br#"{"input": {"NIK": "1"}}"#).unwrap();
        assert_eq!(v["input"]["NIK"], "1");
    }

    #[test]
    fn field_tak_dikenal_menjadi_field_tak_dikenal_bukan_nilai_minimum() {
        let input = serde_json::json!({
            "NIK": "1234567890123456",
            "NAMA_LGKAP": "Budi",
            "TRESHOLD": 10,
            "USER_ID": "x",
            "PASSWORD": "y",
            "IP_USER": "1.2.3.4",
            "transactionId": "z"
        });
        let TolakIntake::InputTidakValid { errors, .. } =
            validasi_input(&input, &input_kontrak()).unwrap_err()
        else {
            panic!("harus input tidak valid");
        };
        let nama: Vec<String> = errors.iter().map(|e| e.nama()).collect();
        for field in [
            "TRESHOLD",
            "USER_ID",
            "PASSWORD",
            "IP_USER",
            "transactionId",
        ] {
            assert!(nama.iter().any(|n| n == field), "{field} harus ditolak");
        }
        assert!(errors.iter().all(|e| e.tipe == "extra_forbidden"));
    }

    #[test]
    fn field_wajib_kosong_ditolak_wajib() {
        let input = serde_json::json!({"NIK": "1234567890123456", "NAMA_LGKAP": "   "});
        let TolakIntake::InputTidakValid { errors, .. } =
            validasi_input(&input, &input_kontrak()).unwrap_err()
        else {
            panic!("harus input tidak valid");
        };
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].nama(), "NAMA_LGKAP");
        assert_eq!(errors[0].tipe, "missing");
        assert!(
            errors[0].ctx.is_none(),
            "ctx tidak pernah memuat nilai yang ditolak"
        );
    }

    #[test]
    fn nama_tidak_wajar_dihitung_dan_tidak_dikembalikan() {
        let panjang = "A".repeat(65);
        let mut input = serde_json::json!({"NIK": "1234567890123456", "NAMA_LGKAP": "Budi"});
        input[panjang.clone()] = serde_json::json!(1);
        input["bad-name!".to_owned()] = serde_json::json!(1);
        // A well-formed unknown key, so the test also pins what *is* echoed.
        input["TRESHOLD".to_owned()] = serde_json::json!(1);
        let TolakIntake::InputTidakValid {
            errors,
            jumlah_nama_tidak_cocok,
        } = validasi_input(&input, &input_kontrak()).unwrap_err()
        else {
            panic!("harus input tidak valid");
        };
        assert_eq!(
            errors.len(),
            1,
            "hanya nama yang bentuknya wajar yang dikembalikan"
        );
        assert_eq!(errors[0].nama(), "TRESHOLD");
        assert_eq!(errors[0].tipe, "extra_forbidden");
        assert_eq!(u32::from(jumlah_nama_tidak_cocok.unwrap()), 2);
        assert!(
            errors
                .iter()
                .all(|e| e.nama() != panjang && e.nama() != "bad-name!")
        );
    }

    #[test]
    fn nama_tidak_wajar_jumlah_nol_kembali_none() {
        // Ketika tidak ada nama field yang tidak wajar, jumlah_nama_tidak_cocok harus None (absen),
        // meski ada kesalahan validasi lain (misal field wajib hilang).
        let kontrak = vec![FieldInputKontrak {
            nama: "NIK".to_owned(),
            tipe: "string".to_owned(),
            wajib: true,
            aturan: None,
        }];
        // Input kosong → NIK wajib hilang, tapi tidak ada field "tidak wajar"
        let input = serde_json::json!({});
        let TolakIntake::InputTidakValid {
            errors,
            jumlah_nama_tidak_cocok,
        } = validasi_input(&input, &kontrak).unwrap_err()
        else {
            panic!("harus input tidak valid");
        };
        assert_eq!(errors.len(), 1, "harus ada error field wajib hilang");
        assert_eq!(errors[0].nama(), "NIK");
        assert_eq!(errors[0].tipe, "missing");
        // jumlah_nama_tidak_cocok harus None karena tidak ada field "tidak wajar" di input
        assert!(
            jumlah_nama_tidak_cocok.is_none(),
            "jumlah_nama_tidak_cocok harus None saat tidak ada nama yang tidak wajar"
        );
    }

    #[test]
    fn input_valid_diterima() {
        let input = serde_json::json!({"NIK": "1234567890123456", "NAMA_LGKAP": "Budi"});
        assert!(validasi_input(&input, &input_kontrak()).is_ok());
    }

    #[test]
    fn field_opsional_boleh_absen_tapi_field_wajib_tidak() {
        let kontrak = vec![
            FieldInputKontrak {
                nama: "NIK".to_owned(),
                tipe: "string".to_owned(),
                wajib: true,
                aturan: None,
            },
            FieldInputKontrak {
                nama: "NAMA_LGKAP".to_owned(),
                tipe: "string".to_owned(),
                wajib: false,
                aturan: None,
            },
        ];
        let tanpa_opsional = serde_json::json!({"NIK": "1234567890123456"});
        assert!(validasi_input(&tanpa_opsional, &kontrak).is_ok());

        let tanpa_wajib = serde_json::json!({"NAMA_LGKAP": "Budi"});
        let TolakIntake::InputTidakValid { errors, .. } =
            validasi_input(&tanpa_wajib, &kontrak).unwrap_err()
        else {
            panic!("harus input tidak valid");
        };
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].nama(), "NIK");
        assert_eq!(errors[0].tipe, "missing");
    }

    // ------------------------------------------------ aturan parameter (D6, 2026-11-20)

    use crate::api::admin::RuleValidasi;
    use crate::api::enums::RuleJenis;
    use crate::downstream::aturan::AturanInput;
    use serde_json::json;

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

    fn kolom(nama: &str, wajib: bool, r: Option<RuleValidasi>) -> FieldInputKontrak {
        FieldInputKontrak {
            nama: nama.to_owned(),
            tipe: "string".to_owned(),
            wajib,
            aturan: r.map(|r| AturanInput::dari_rule(nama, &r).expect("aturan sah")),
        }
    }

    /// NIK wajib dengan regex, NAMA_LGKP opsional dengan panjang, JK opsional
    /// enum, TGL_LHR opsional tanggal.
    fn kontrak_beraturan() -> Vec<FieldInputKontrak> {
        let mut nik = rule(RuleJenis::Regex);
        nik.pola = Some(r"\d{16}".to_owned());
        let mut nama = rule(RuleJenis::Panjang);
        nama.panjang_min = Some(2);
        nama.panjang_maks = Some(10);
        let mut jk = rule(RuleJenis::Enum);
        jk.nilai_diizinkan = Some(vec!["L".to_owned(), "P".to_owned()]);
        let mut tgl = rule(RuleJenis::FormatTanggal);
        tgl.format_tanggal = Some("dd/MM/yyyy".to_owned());
        vec![
            kolom("NIK", true, Some(nik)),
            kolom("NAMA_LGKP", false, Some(nama)),
            kolom("JK", false, Some(jk)),
            kolom("TGL_LHR", false, Some(tgl)),
        ]
    }

    fn galat_input(input: &Value, kontrak: &[FieldInputKontrak]) -> Vec<ValidationErrorItem> {
        match validasi_input(input, kontrak).unwrap_err() {
            TolakIntake::InputTidakValid { errors, .. } => errors,
            lain => panic!("harus input tidak valid: {lain:?}"),
        }
    }

    #[test]
    fn elemen_wajib_hilang_null_atau_kosong_ditolak_wajib() {
        let kontrak = kontrak_beraturan();
        for nik in [None, Some(Value::Null), Some(json!("")), Some(json!("   "))] {
            let mut input = json!({"NAMA_LGKP": "Budi"});
            if let Some(v) = nik.clone() {
                input["NIK"] = v;
            }
            let e = galat_input(&input, &kontrak);
            assert_eq!(e.len(), 1, "{nik:?}");
            assert_eq!(
                (e[0].nama().as_str(), e[0].tipe.as_str()),
                ("NIK", "missing")
            );
        }
    }

    #[test]
    fn elemen_opsional_hilang_null_atau_kosong_diterima_tanpa_memeriksa_aturan() {
        let kontrak = kontrak_beraturan();
        // Hanya NIK yang dikirim.
        assert!(validasi_input(&json!({"NIK": "1234567890123456"}), &kontrak).is_ok());
        // Opsional null, kosong, atau spasi saja: aturan tidak dipakai (panjang
        // min 2, enum, dan tanggal semuanya akan menolak nilai ini).
        for kosong in [Value::Null, json!(""), json!("  ")] {
            let input = json!({
                "NIK": "1234567890123456",
                "NAMA_LGKP": kosong, "JK": kosong, "TGL_LHR": kosong
            });
            assert!(validasi_input(&input, &kontrak).is_ok(), "{kosong:?}");
        }
    }

    #[test]
    fn nilai_terisi_yang_melanggar_aturan_ditolak_per_field_dengan_kode() {
        let kontrak = kontrak_beraturan();
        let input = json!({
            "NIK": "12345",
            "NAMA_LGKP": "B",
            "JK": "X",
            "TGL_LHR": "31/02/2024"
        });
        let e = galat_input(&input, &kontrak);
        let ringkas: Vec<(String, &str, Option<serde_json::Value>)> = e
            .iter()
            .map(|x| {
                (
                    x.nama(),
                    x.tipe.as_str(),
                    x.ctx.clone().map(serde_json::Value::Object),
                )
            })
            .collect();
        assert_eq!(
            ringkas,
            [
                ("NIK".to_owned(), "string_pattern_mismatch", None),
                (
                    "NAMA_LGKP".to_owned(),
                    "string_too_short",
                    Some(json!({"min_length": 2}))
                ),
                (
                    "JK".to_owned(),
                    "enum",
                    Some(json!({"expected": ["L", "P"]}))
                ),
                (
                    "TGL_LHR".to_owned(),
                    "date_format",
                    Some(json!({"format": "dd/MM/yyyy"}))
                ),
            ]
        );
        let panjang = json!({"NIK": "1234567890123456", "NAMA_LGKP": "Budi Sintetis Panjang"});
        let e = galat_input(&panjang, &kontrak);
        assert_eq!(
            (e[0].nama(), e[0].tipe.as_str()),
            ("NAMA_LGKP".to_owned(), "string_too_long")
        );
        assert_eq!(
            e[0].ctx.clone().map(serde_json::Value::Object),
            Some(json!({"max_length": 10}))
        );
    }

    #[test]
    fn nilai_sah_lolos_semua_aturan() {
        let input = json!({
            "NIK": "1234567890123456",
            "NAMA_LGKP": "Budi",
            "JK": "L",
            "TGL_LHR": "29/02/2024"
        });
        assert!(validasi_input(&input, &kontrak_beraturan()).is_ok());
    }

    #[test]
    fn aturan_memeriksa_teks_yang_akan_dirender_untuk_angka() {
        let mut pola = rule(RuleJenis::Regex);
        pola.pola = Some(r"\d{3}".to_owned());
        let kontrak = vec![kolom("KODE", false, Some(pola))];
        assert!(validasi_input(&json!({"KODE": 123}), &kontrak).is_ok());
        let e = galat_input(&json!({"KODE": 1234}), &kontrak);
        assert_eq!(e[0].tipe, "string_pattern_mismatch");
    }

    #[test]
    fn tipe_salah_didahulukan_dan_satu_error_per_field() {
        let kontrak = kontrak_beraturan();
        let e = galat_input(&json!({"NIK": ["1"], "JK": {"a": 1}}), &kontrak);
        assert_eq!(e.len(), 2);
        assert!(e.iter().all(|x| x.tipe == "string_type"), "{e:?}");
    }

    #[test]
    fn galat_aturan_tidak_membocorkan_nilai_pola_atau_daftar() {
        let kontrak = kontrak_beraturan();
        let input = json!({
            "NIK": "NIK-SINTETIS-RAHASIA", "JK": "JK-SINTETIS-RAHASIA",
            "NAMA_LGKP": "N", "TGL_LHR": "TGL-SINTETIS-RAHASIA"
        });
        let teks = format!("{:?}", galat_input(&input, &kontrak));
        // The date layout is configuration and is shown on purpose (`ctx.format`).
        for rahasia in ["SINTETIS-RAHASIA", "\\d{16}"] {
            assert!(!teks.contains(rahasia), "{rahasia}: {teks}");
        }
    }

    #[test]
    fn input_bukan_objek_ditolak() {
        let galat = validasi_input(&serde_json::json!([1, 2]), &input_kontrak()).unwrap_err();
        let TolakIntake::InputTidakValid { errors, .. } = galat else {
            panic!("harus input tidak valid");
        };
        assert_eq!(errors[0].nama(), "input");
        assert_eq!(errors[0].tipe, "dict_type");
    }

    #[test]
    fn error_body_tidak_bocor_input_nik_secret() {
        // AC: error body hanya boleh punya field nama, kode, batas (jika ada);
        // tidak boleh ada nilai input, NIK, atau secret.
        let input = serde_json::json!({
            "NIK": "1234567890123456",
            "NAMA_LGKAP": "   ",
            "secret_field": "rahasia"
        });
        let TolakIntake::InputTidakValid { errors, .. } =
            validasi_input(&input, &input_kontrak()).unwrap_err()
        else {
            panic!("harus input tidak valid");
        };
        // Serialize errors ke JSON
        let errors_json = serde_json::to_string(&errors).unwrap();
        // Pastikan tidak ada NIK, nilai rahasia, atau secret di dalam body
        assert!(
            !errors_json.contains("1234567890123456"),
            "NIK bocor ke error body"
        );
        assert!(
            !errors_json.contains("rahasia"),
            "nilai secret bocor ke error body"
        );
        // Cek struktur: hanya field, kode, batas
        for err in &errors {
            assert!(!err.nama().is_empty(), "field harus ada");
            assert!(!err.tipe.is_empty(), "type harus ada");
            assert!(!err.msg.is_empty(), "msg harus ada");
            // batas bisa None atau Some
        }
    }

    #[test]
    fn tipe_number_menolak_string() {
        let kontrak = vec![FieldInputKontrak {
            nama: "jumlah".to_owned(),
            tipe: "number".to_owned(),
            wajib: true,
            aturan: None,
        }];
        let galat = validasi_input(&serde_json::json!({"jumlah": "12"}), &kontrak).unwrap_err();
        let TolakIntake::InputTidakValid { errors, .. } = galat else {
            panic!("harus input tidak valid");
        };
        assert_eq!(errors[0].tipe, "float_type");
    }

    #[test]
    fn tipe_string_menolak_objek_dan_array() {
        let kontrak = vec![FieldInputKontrak {
            nama: "NIK".to_owned(),
            tipe: "string".to_owned(),
            wajib: true,
            aturan: None,
        }];
        // Objek harus ditolak untuk field string
        let galat_objek =
            validasi_input(&serde_json::json!({"NIK": {"nested": "value"}}), &kontrak).unwrap_err();
        let TolakIntake::InputTidakValid { errors, .. } = galat_objek else {
            panic!("harus input tidak valid");
        };
        assert_eq!(errors[0].tipe, "string_type");
        // Array harus ditolak untuk field string
        let galat_array =
            validasi_input(&serde_json::json!({"NIK": ["1", "2"]}), &kontrak).unwrap_err();
        let TolakIntake::InputTidakValid { errors, .. } = galat_array else {
            panic!("harus input tidak valid");
        };
        assert_eq!(errors[0].tipe, "string_type");
    }

    #[test]
    fn metadata_kunci_tak_dikenal_memakai_kode_metadata() {
        let kontrak = vec![FieldMetadataKontrak {
            nama_field: "status_penerima_manfaat".to_owned(),
            wajib: true,
            nilai_diizinkan: Some(vec!["ya".to_owned(), "tidak".to_owned()]),
        }];
        let metadata = serde_json::json!({"status_penerima_manfaat": "ya", "lain": 1});
        let TolakIntake::MetadataTidakValid { errors, .. } =
            validasi_metadata(&metadata, &kontrak).unwrap_err()
        else {
            panic!("harus metadata tidak valid");
        };
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].nama(), "lain");
        assert_eq!(errors[0].tipe, "extra_forbidden");
    }

    #[test]
    fn metadata_di_luar_daftar_tertutup_ditolak() {
        let kontrak = vec![FieldMetadataKontrak {
            nama_field: "status_penerima_manfaat".to_owned(),
            wajib: true,
            nilai_diizinkan: Some(vec!["ya".to_owned(), "tidak".to_owned()]),
        }];
        let metadata = serde_json::json!({"status_penerima_manfaat": "mungkin"});
        let TolakIntake::MetadataTidakValid { errors, .. } =
            validasi_metadata(&metadata, &kontrak).unwrap_err()
        else {
            panic!("harus metadata tidak valid");
        };
        assert_eq!(errors[0].tipe, "enum");
    }

    #[test]
    fn idempotency_key_pada_sync_ditolak() {
        let galat = baca_idempotency_key(Some("abc"), false).unwrap_err();
        assert_eq!(galat, TolakIntake::IdempotencyKeyTidakDidukung);
    }

    #[test]
    fn idempotency_key_terlalu_panjang_ditolak() {
        let panjang = "a".repeat(IDEMPOTENCY_KEY_MAKS + 1);
        let galat = baca_idempotency_key(Some(&panjang), true).unwrap_err();
        assert_eq!(galat, TolakIntake::IdempotencyKeyTidakSah);
    }

    #[test]
    fn idempotency_key_di_tepi_batas_diterima_dan_dirapikan() {
        let pas = "a".repeat(IDEMPOTENCY_KEY_MAKS);
        let k = baca_idempotency_key(Some(&format!("  {pas}  ")), true)
            .unwrap()
            .unwrap();
        assert_eq!(k.as_str().len(), IDEMPOTENCY_KEY_MAKS);
        assert_eq!(k.as_str(), pas);
    }

    #[test]
    fn idempotency_key_dengan_spasi_di_tengah_ditolak_seperti_check_kolom() {
        let galat = baca_idempotency_key(Some("kunci uji"), true).unwrap_err();
        assert_eq!(galat, TolakIntake::IdempotencyKeyTidakSah);
    }

    /// Himpunan karakter yang dijanjikan spek: 0x21 sampai 0x7E (tanpa spasi), sama dengan CHECK kolom
    /// `request.idempotency_key` (`^[\x21-\x7e]+$`). Setiap byte ASCII diperiksa terhadap aturan itu.
    #[test]
    fn idempotency_key_menerima_tepat_0x21_sampai_0x7e() {
        for b in 0u8..=0x7f {
            let kunci = format!("k{}k", b as char);
            let hasil = baca_idempotency_key(Some(&kunci), true);
            if (0x21..=0x7e).contains(&b) {
                assert!(hasil.is_ok(), "byte 0x{b:02x} harus diterima");
            } else {
                assert_eq!(
                    hasil,
                    Err(TolakIntake::IdempotencyKeyTidakSah),
                    "byte 0x{b:02x} harus ditolak"
                );
            }
        }
        // Spasi di tepi dirapikan (trim), bukan ditolak; spasi di tengah ditolak.
        assert_eq!(
            baca_idempotency_key(Some("  abc  "), true)
                .unwrap()
                .unwrap()
                .as_str(),
            "abc"
        );
    }

    #[test]
    fn sidik_idempoten_tidak_bergantung_urutan_kunci() {
        let e = uuid::Uuid::nil();
        let kunci = b"kunci-hmac-sintetis";
        let a = serde_json::json!({"input": {"NIK": "1", "NAMA_LGKAP": "B"}, "metadata": {}});
        let b = serde_json::json!({"metadata": {}, "input": {"NAMA_LGKAP": "B", "NIK": "1"}});
        assert_eq!(sidik_idempoten(kunci, e, &a), sidik_idempoten(kunci, e, &b));
    }

    #[test]
    fn sidik_idempoten_berbeda_untuk_isi_berbeda() {
        let e = uuid::Uuid::nil();
        let kunci = b"kunci-hmac-sintetis";
        let a = serde_json::json!({"input": {"NIK": "1"}});
        let b = serde_json::json!({"input": {"NIK": "2"}});
        assert_ne!(sidik_idempoten(kunci, e, &a), sidik_idempoten(kunci, e, &b));
    }

    #[test]
    fn sidik_idempoten_bergantung_kunci_hmac() {
        let e = uuid::Uuid::nil();
        let a = serde_json::json!({"input": {"NIK": "1"}});
        assert_ne!(
            sidik_idempoten(b"satu", e, &a),
            sidik_idempoten(b"dua", e, &a)
        );
    }

    #[test]
    fn sidik_idempoten_berbentuk_hex_64_untuk_kolom() {
        let s = sidik_idempoten(b"k", uuid::Uuid::nil(), &serde_json::json!({}));
        assert_eq!(s.len(), 64);
        assert!(
            s.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
    }

    #[test]
    fn sidik_idempoten_membedakan_endpoint() {
        let kunci = b"k";
        let a = serde_json::json!({"input": {"NIK": "1"}});
        assert_ne!(
            sidik_idempoten(kunci, uuid::Uuid::nil(), &a),
            sidik_idempoten(kunci, uuid::Uuid::max(), &a)
        );
    }

    // ------------------------------------------------ type, msg and ctx per item (2026-11-20)

    fn pesan_dari(errors: &[ValidationErrorItem], field: &str) -> (String, String) {
        let e = errors
            .iter()
            .find(|e| e.nama() == field)
            .unwrap_or_else(|| panic!("tidak ada error untuk {field}: {errors:?}"));
        (e.tipe.clone(), e.msg.clone())
    }

    fn ctx_dari(errors: &[ValidationErrorItem], field: &str) -> Option<Value> {
        errors
            .iter()
            .find(|e| e.nama() == field)
            .and_then(|e| e.ctx.clone())
            .map(Value::Object)
    }

    fn kontrak_dengan_angka() -> Vec<FieldInputKontrak> {
        let mut kontrak = kontrak_beraturan();
        kontrak.push(FieldInputKontrak {
            nama: "JUMLAH".to_owned(),
            tipe: "number".to_owned(),
            wajib: false,
            aturan: None,
        });
        kontrak
    }

    #[test]
    fn setiap_type_membawa_msg_dan_ctx_tanpa_nilai_yang_dikirim() {
        let kontrak = kontrak_dengan_angka();
        let input = json!({
            "NIK": "RAHASIA-1234",
            "NAMA_LGKP": "B",
            "JK": "X-RAHASIA",
            "TGL_LHR": "2024-02-31",
            "JUMLAH": "RAHASIA-teks",
            "AGAMA": "RAHASIA-lain",
        });
        let errors = galat_input(&input, &kontrak);
        let ambil = |f: &str| pesan_dari(&errors, f);
        assert_eq!(
            ambil("NIK"),
            (
                "string_pattern_mismatch".into(),
                "NIK does not match the required format".into()
            )
        );
        assert_eq!(
            ambil("NAMA_LGKP"),
            (
                "string_too_short".into(),
                "NAMA_LGKP must be at least 2 characters".into()
            )
        );
        assert_eq!(
            ctx_dari(&errors, "NAMA_LGKP"),
            Some(json!({"min_length": 2}))
        );
        assert_eq!(
            ambil("JK"),
            ("enum".into(), "JK must be one of: L, P".into())
        );
        assert_eq!(
            ctx_dari(&errors, "JK"),
            Some(json!({"expected": ["L", "P"]}))
        );
        assert_eq!(
            ambil("TGL_LHR"),
            (
                "date_format".into(),
                "TGL_LHR must be a date in format dd/MM/yyyy".into()
            )
        );
        assert_eq!(
            ctx_dari(&errors, "TGL_LHR"),
            Some(json!({"format": "dd/MM/yyyy"}))
        );
        assert_eq!(
            ambil("JUMLAH"),
            ("float_type".into(), "JUMLAH must be a number".into())
        );
        assert_eq!(
            ambil("AGAMA"),
            (
                "extra_forbidden".into(),
                "AGAMA is not an input element of this endpoint".into()
            )
        );
        assert_eq!(ctx_dari(&errors, "NIK"), None, "tanpa pola regex");
        // Lokasi: [input, nama]; tidak ada `input` (nilai) di mana pun.
        let semua = serde_json::to_value(&errors).unwrap();
        let nik = semua
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["loc"] == json!(["input", "NIK"]));
        assert!(nik.is_some(), "loc [input, NIK]: {semua}");
        assert!(
            semua
                .as_array()
                .unwrap()
                .iter()
                .all(|e| e.get("input").is_none())
        );
        let json = semua.to_string();
        assert!(!json.contains("RAHASIA"), "nilai dikirim bocor: {json}");
        assert!(!json.contains(r"\\d"), "pola regex bocor: {json}");
    }

    #[test]
    fn msg_wajib_tipe_json_dan_terlalu_panjang() {
        let kontrak = kontrak_dengan_angka();
        // NIK hilang (wajib), JUMLAH berupa string, nama terlalu panjang.
        let errors = galat_input(
            &json!({"NAMA_LGKP": "Budi Santoso Panjang", "JUMLAH": "dua"}),
            &kontrak,
        );
        assert_eq!(
            pesan_dari(&errors, "NIK"),
            ("missing".into(), "NIK is required".into())
        );
        assert_eq!(
            pesan_dari(&errors, "NAMA_LGKP"),
            (
                "string_too_long".into(),
                "NAMA_LGKP must be at most 10 characters".into()
            )
        );
        assert_eq!(
            ctx_dari(&errors, "NAMA_LGKP"),
            Some(json!({"max_length": 10}))
        );
        let TolakIntake::InputTidakValid { errors, .. } =
            validasi_input(&json!([]), &kontrak).unwrap_err()
        else {
            panic!("harus input tidak valid");
        };
        assert_eq!(errors[0].msg, "input must be an object");
        assert_eq!(errors[0].tipe, "dict_type");
        assert_eq!(errors[0].loc, vec![LocSegment::Nama("input".into())]);
    }

    #[test]
    fn message_aturan_menggantikan_msg_bawaan_hanya_untuk_pelanggaran_aturan() {
        let mut nik = rule(RuleJenis::Regex);
        nik.pola = Some(r"\d{16}".to_owned());
        nik.pesan = Some("NIK harus 16 digit angka".to_owned());
        let kontrak = vec![kolom("NIK", true, Some(nik)), kolom("NAMA", false, None)];
        // Pelanggaran aturan memakai pesan admin.
        let errors = galat_input(&json!({"NIK": "123"}), &kontrak);
        assert_eq!(errors[0].tipe, "string_pattern_mismatch");
        assert_eq!(errors[0].msg, "NIK harus 16 digit angka");
        // missing dan extra_forbidden tetap bawaan.
        let errors = galat_input(&json!({"X": "1"}), &kontrak);
        assert_eq!(pesan_dari(&errors, "NIK").1, "NIK is required");
        assert_eq!(
            pesan_dari(&errors, "X").1,
            "X is not an input element of this endpoint"
        );
    }

    #[test]
    fn metadata_membawa_type_msg_dan_ctx_tanpa_nilai() {
        let kontrak = vec![FieldMetadataKontrak {
            nama_field: "tujuan".to_owned(),
            wajib: true,
            nilai_diizinkan: Some(vec!["verifikasi".to_owned(), "audit".to_owned()]),
        }];
        let TolakIntake::MetadataTidakValid { errors, .. } =
            validasi_metadata(&json!({"tujuan": "RAHASIA", "lain": 1}), &kontrak).unwrap_err()
        else {
            panic!("harus metadata tidak valid");
        };
        assert_eq!(
            pesan_dari(&errors, "tujuan"),
            (
                "enum".into(),
                "tujuan must be one of: verifikasi, audit".into()
            )
        );
        assert_eq!(
            ctx_dari(&errors, "tujuan"),
            Some(json!({"expected": ["verifikasi", "audit"]}))
        );
        assert_eq!(
            pesan_dari(&errors, "lain").1,
            "lain is not a metadata field of this endpoint"
        );
        assert!(
            serde_json::to_value(&errors)
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["loc"] == json!(["metadata", "tujuan"]))
        );
        assert!(!serde_json::to_string(&errors).unwrap().contains("RAHASIA"));
        let TolakIntake::MetadataTidakValid { errors, .. } =
            validasi_metadata(&json!({}), &kontrak).unwrap_err()
        else {
            panic!("harus metadata tidak valid");
        };
        assert_eq!(errors[0].msg, "tujuan is required");
        assert_eq!(errors[0].tipe, "missing");
    }
}
