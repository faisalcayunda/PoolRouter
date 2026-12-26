//! The route selector (ADR-0014 D5): a pure function from the active routes of a downstream pool to the order in which
//! their accounts are asked for a token.
//!
//! The order is a preference, not a decision. The caller asks the first account for a token and moves to the next only
//! when that account refuses, so under load `urutan` spills over from priority 1 to priority 2, and `berbobot` follows its
//! weights as long as no account refuses (D5 butir 6).
//!
//! No I/O and no clock. The two sources of change enter as arguments: a per-process cursor for `round_robin` and a
//! [`SumberAcakRute`] for `berbobot`, so every test can pin them.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, Once};

use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use uuid::Uuid;

/// `downstream_pool.strategi_rute`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StrategiRute {
    /// Fallback by priority: `(prioritas_rute, upstream_pool_id)`.
    Urutan,
    /// The accounts in id order, rotated by a per-process cursor.
    RoundRobin,
    /// A weighted random permutation (Efraimidis-Spirakis).
    Berbobot,
}

impl StrategiRute {
    /// The value stored in the column; `None` for anything the CHECK constraint would refuse.
    pub fn dari_kolom(s: &str) -> Option<Self> {
        match s {
            "urutan" => Some(Self::Urutan),
            "round_robin" => Some(Self::RoundRobin),
            "berbobot" => Some(Self::Berbobot),
            _ => None,
        }
    }

    pub fn sebagai_kolom(self) -> &'static str {
        match self {
            Self::Urutan => "urutan",
            Self::RoundRobin => "round_robin",
            Self::Berbobot => "berbobot",
        }
    }
}

/// One active route of a downstream pool, as the selector sees it. `prioritas_rute` is 1..=100 (1 is tried first) and
/// `bobot` is 1..=1000 in the database; the selector still returns every account for values outside those ranges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuteAkun {
    pub upstream_pool_id: Uuid,
    pub prioritas_rute: i16,
    pub bobot: i16,
}

/// Source of the random fractions behind `berbobot`. Injected so tests are deterministic.
pub trait SumberAcakRute: Send + Sync {
    /// A fraction in the half-open interval (0, 1]: zero is excluded because the weighted key is `u^(1/w)`.
    fn pecahan(&self) -> f64;
}

/// Production source, backed by `aws-lc-rs` (ADR-0004 section 4.4). `SystemRandom` holds no state, so it is built per draw
/// and this stays a unit struct.
#[derive(Clone, Copy, Debug, Default)]
pub struct AcakRuteAwsLc;

impl SumberAcakRute for AcakRuteAwsLc {
    fn pecahan(&self) -> f64 {
        let mut buf = [0u8; 8];
        // A failing system RNG is not recoverable here. A constant fraction makes every account draw the same, so
        // `berbobot` degrades to "heaviest first": the order stays valid and nothing is skipped. It is logged once per
        // process (one line, not one per request) so the degradation is not silent.
        if SystemRandom::new().fill(&mut buf).is_err() {
            static LAPOR: Once = Once::new();
            LAPOR.call_once(|| {
                tracing::warn!("the system RNG failed; berbobot route order falls back to heaviest first until it recovers");
            });
            return 0.5;
        }
        // 53 random bits, shifted by one so that the result is in (0, 1] and every value is exactly representable.
        let bits = u64::from_le_bytes(buf) >> 11;
        (bits as f64 + 1.0) / (1u64 << 53) as f64
    }
}

/// Test source: hands out its values in order and starts again at the first one when it runs out (an empty list gives
/// 1.0). The cursor is interior state because [`SumberAcakRute::pecahan`] takes `&self`; build it with
/// [`AcakRuteTetap::baru`].
pub struct AcakRuteTetap(pub Vec<f64>, AtomicUsize);

impl AcakRuteTetap {
    pub fn baru(nilai: Vec<f64>) -> Self {
        Self(nilai, AtomicUsize::new(0))
    }
}

impl SumberAcakRute for AcakRuteTetap {
    fn pecahan(&self) -> f64 {
        if self.0.is_empty() {
            return 1.0;
        }
        let i = self.1.fetch_add(1, Ordering::Relaxed);
        self.0[i % self.0.len()]
    }
}

/// Per-process counter for `round_robin`, one per downstream pool (ADR-0014 D5 butir 3). Each webserver replica and the
/// dispatcher keep their own, so the total spread is only roughly even; fairness is not a correctness property.
#[derive(Default)]
pub struct KursorRute {
    per_pool: Mutex<HashMap<Uuid, u64>>,
}

impl KursorRute {
    pub fn baru() -> Self {
        Self::default()
    }

    /// The current value for the downstream pool (0 the first time), then advances it.
    pub fn ambil(&self, downstream_pool_id: Uuid) -> u64 {
        // The critical section is a map update that cannot panic half-way, so a poisoned lock holds valid data.
        let mut peta = self.per_pool.lock().unwrap_or_else(|e| e.into_inner());
        let nilai = peta.entry(downstream_pool_id).or_insert(0);
        let sekarang = *nilai;
        *nilai = nilai.wrapping_add(1);
        sekarang
    }
}

/// The accounts of `rute` in the order to ask them for a token. The result holds every input account exactly once.
///
/// - `Urutan`: by `(prioritas_rute, upstream_pool_id)`; equal priorities fall back to id order, so the order is stable.
/// - `RoundRobin`: ids ascending, rotated left by `kursor % n`.
/// - `Berbobot`: Efraimidis-Spirakis. Account i gets the key `u_i^(1/bobot_i)` with `u_i` from `acak`, and the keys are
///   sorted descending, so account i comes first with probability `bobot_i / sum(bobot)`. The draws are taken in
///   ascending id order, one per account, so the result does not depend on the order of the input slice.
/// - `hindari`: a retry passes the account of its previous attempt (anti-affinity, D5 butir 5). It moves to the end, behind
///   the others in their computed order, only when there is more than one route.
///
/// Zero or one route is returned as is, without a draw.
pub fn urutkan_rute(
    strategi: StrategiRute,
    rute: &[RuteAkun],
    kursor: u64,
    acak: &dyn SumberAcakRute,
    hindari: Option<Uuid>,
) -> Vec<Uuid> {
    if rute.len() <= 1 {
        return rute.iter().map(|r| r.upstream_pool_id).collect();
    }
    let mut urut: Vec<RuteAkun> = rute.to_vec();
    match strategi {
        StrategiRute::Urutan => urut.sort_by_key(|r| (r.prioritas_rute, r.upstream_pool_id)),
        StrategiRute::RoundRobin => {
            urut.sort_by_key(|r| r.upstream_pool_id);
            // n > 1 here, and `kursor % n < n` always fits usize.
            let geser = (kursor % urut.len() as u64) as usize;
            urut.rotate_left(geser);
        }
        StrategiRute::Berbobot => {
            urut.sort_by_key(|r| r.upstream_pool_id);
            let mut kunci: Vec<(f64, RuteAkun)> = urut
                .into_iter()
                .map(|r| (acak.pecahan().powf(1.0 / f64::from(r.bobot.max(1))), r))
                .collect();
            // Stable sort: equal keys keep the id order they were drawn in.
            kunci.sort_by(|a, b| b.0.total_cmp(&a.0));
            urut = kunci.into_iter().map(|(_, r)| r).collect();
        }
    }
    let mut hasil: Vec<Uuid> = urut.iter().map(|r| r.upstream_pool_id).collect();
    if let Some(h) = hindari {
        // A stable partition: the avoided account goes last, the others keep their order.
        hasil.sort_by_key(|id| *id == h);
    }
    hasil
}
