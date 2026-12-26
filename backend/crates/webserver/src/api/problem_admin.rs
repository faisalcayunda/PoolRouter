//! RFC 9457 problem body for the admin API. Separate from the downstream
//! `Problem` so an admin-only code never leaks into the frozen external
//! contract (D-2): the admin body carries its own code set, its own
//! `ValidasiError` (with `posisi`), and admin-only fields.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use super::enums::ObjectKind;
use super::problem::{ProblemKodeAdmin, ValidasiErrorAdmin, WithheldNameCount, title_dari_status};

/// RFC 9457 problem body for every admin 4xx/5xx. `detail` never contains
/// input values, NIK or secrets (R-16).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProblemAdmin {
    /// HTTP status, 400..=599.
    #[schema(minimum = 400, maximum = 599)]
    pub status: u16,
    /// HTTP reason phrase of `status`, for example `Not Found`. There is no
    /// `type` member: its absence means `about:blank` (RFC 9457).
    pub title: String,
    /// Machine identifier from a closed list.
    #[serde(rename = "code")]
    pub kode: ProblemKodeAdmin,
    /// English sentence summarising the problem; never an input value.
    pub detail: String,
    /// Failing fields; on 422 `validation_error` and `required_metadata_missing`. A 409 state conflict (`sso_state_conflict`, `user_state_conflict`) carries one item with an empty `loc` whose `type` names the sub-case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub errors: Option<Vec<ValidasiErrorAdmin>>,
    /// Withheld-name count (D6); same rule as the downstream body.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jumlah_nama_tidak_cocok: Option<WithheldNameCount>,
    /// Kind of the inactive object; only on `object_inactive`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jenis_objek: Option<ObjectKind>,
    /// `request_id` the failure belongs to, when the operation names one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<Uuid>,
}

impl ProblemAdmin {
    pub fn new(kode: ProblemKodeAdmin, status: u16) -> Self {
        Self {
            status,
            title: title_dari_status(status),
            kode,
            detail: kode.detail_bawaan().to_owned(),
            errors: None,
            jumlah_nama_tidak_cocok: None,
            jenis_objek: None,
            request_id: None,
        }
    }

    /// Placeholder body of the 501 handler stubs.
    pub fn stub() -> Self {
        Self::new(ProblemKodeAdmin::ValidasiGagal, 501)
    }
}

impl Default for ProblemAdmin {
    fn default() -> Self {
        Self::stub()
    }
}
