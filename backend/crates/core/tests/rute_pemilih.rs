//! The pure route selector (ADR-0014 D5): the order in which the accounts of one downstream pool are asked for a token.
//!
//! Nothing here touches a database, Redis or a clock. The randomness of `berbobot` enters through `SumberAcakRute`, so the
//! statistical test runs on a fixed seed and a fixed N: it either always passes or always fails.

use std::collections::HashSet;

use poolrouter_core::rute::{
    AcakRuteAwsLc, AcakRuteTetap, KursorRute, RuteAkun, StrategiRute, SumberAcakRute, urutkan_rute,
};
use proptest::prelude::*;
use uuid::Uuid;

const SEMUA: [StrategiRute; 3] = [
    StrategiRute::Urutan,
    StrategiRute::RoundRobin,
    StrategiRute::Berbobot,
];

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn akun(n: u128, prioritas_rute: i16, bobot: i16) -> RuteAkun {
    RuteAkun {
        upstream_pool_id: id(n),
        prioritas_rute,
        bobot,
    }
}

/// A source that must never be asked: `urutan` and `round_robin` are deterministic.
struct TanpaAcak;

impl SumberAcakRute for TanpaAcak {
    fn pecahan(&self) -> f64 {
        panic!("this strategy must not draw a random number");
    }
}

/// xorshift64*: a seeded stream of fractions in (0, 1], enough for a distribution test.
fn aliran(seed: u64, n: usize) -> Vec<f64> {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            let r = x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11; // 53 bits
            (r as f64 + 1.0) / (1u64 << 53) as f64
        })
        .collect()
}

#[test]
fn strategy_names_round_trip_through_the_column_values() {
    for s in SEMUA {
        assert_eq!(StrategiRute::dari_kolom(s.sebagai_kolom()), Some(s));
    }
    assert_eq!(StrategiRute::Urutan.sebagai_kolom(), "urutan");
    assert_eq!(StrategiRute::RoundRobin.sebagai_kolom(), "round_robin");
    assert_eq!(StrategiRute::Berbobot.sebagai_kolom(), "berbobot");
    assert_eq!(StrategiRute::dari_kolom("acak"), None);
    assert_eq!(StrategiRute::dari_kolom(""), None);
    assert_eq!(StrategiRute::dari_kolom("URUTAN"), None);
}

#[test]
fn urutan_sorts_by_priority_then_by_id() {
    // priorities 2, 1, 1, 3; the two priority-1 accounts tie and fall back to id order.
    let rute = [
        akun(40, 2, 1),
        akun(30, 1, 1),
        akun(20, 1, 1),
        akun(10, 3, 1),
    ];
    let urutan = urutkan_rute(StrategiRute::Urutan, &rute, 0, &TanpaAcak, None);
    assert_eq!(urutan, vec![id(20), id(30), id(40), id(10)]);
}

#[test]
fn urutan_ignores_cursor_and_input_order() {
    let rute = [akun(3, 1, 1), akun(1, 1, 1), akun(2, 1, 1)];
    let dibalik: Vec<RuteAkun> = rute.iter().rev().copied().collect();
    let dasar = urutkan_rute(StrategiRute::Urutan, &rute, 0, &TanpaAcak, None);
    assert_eq!(dasar, vec![id(1), id(2), id(3)]);
    for kursor in [0, 1, 7, u64::MAX] {
        assert_eq!(
            urutkan_rute(StrategiRute::Urutan, &dibalik, kursor, &TanpaAcak, None),
            dasar
        );
    }
}

#[test]
fn round_robin_with_cursor_zero_to_n_yields_each_account_first_exactly_once() {
    let rute = [akun(3, 1, 1), akun(1, 1, 1), akun(2, 1, 1), akun(4, 1, 1)];
    let pertama: Vec<Uuid> = (0..4)
        .map(|k| urutkan_rute(StrategiRute::RoundRobin, &rute, k, &TanpaAcak, None)[0])
        .collect();
    assert_eq!(pertama, vec![id(1), id(2), id(3), id(4)]);
    assert_eq!(pertama.iter().collect::<HashSet<_>>().len(), 4);
    // the rest of each order is the same ring, rotated
    assert_eq!(
        urutkan_rute(StrategiRute::RoundRobin, &rute, 2, &TanpaAcak, None),
        vec![id(3), id(4), id(1), id(2)]
    );
    // the cursor is taken modulo n, so it can run for ever
    assert_eq!(
        urutkan_rute(
            StrategiRute::RoundRobin,
            &rute,
            4 * 1_000_003 + 1,
            &TanpaAcak,
            None
        ),
        urutkan_rute(StrategiRute::RoundRobin, &rute, 1, &TanpaAcak, None)
    );
    assert_eq!(
        urutkan_rute(StrategiRute::RoundRobin, &rute, u64::MAX, &TanpaAcak, None)[0],
        id(((u64::MAX % 4) + 1) as u128)
    );
}

#[test]
fn round_robin_ignores_priority_and_weight() {
    let rute = [akun(1, 9, 1), akun(2, 1, 1000), akun(3, 5, 7)];
    assert_eq!(
        urutkan_rute(StrategiRute::RoundRobin, &rute, 0, &TanpaAcak, None),
        vec![id(1), id(2), id(3)]
    );
}

/// Weights 3:1 and 4,000 draws of two fractions (one per account) from a fixed seed. Efraimidis-Spirakis puts account i
/// first with probability w_i / sum(w) = 0.75; the standard deviation at N = 4,000 is 0.0068, and the recorded
/// tolerance is 0.03 (4.4 sigma), so the fixed seed has a wide margin and the test stays a distribution check.
#[test]
fn berbobot_puts_the_heavy_account_first_at_its_weight_share() {
    const N: usize = 4_000;
    const TOLERANSI: f64 = 0.03;
    let rute = [akun(1, 1, 3), akun(2, 1, 1)];
    let acak = AcakRuteTetap::baru(aliran(0x9E37_79B9_7F4A_7C15, 2 * N));
    let berat_pertama = (0..N)
        .filter(|_| urutkan_rute(StrategiRute::Berbobot, &rute, 0, &acak, None)[0] == id(1))
        .count();
    let bagian = berat_pertama as f64 / N as f64;
    assert!(
        (bagian - 0.75).abs() <= TOLERANSI,
        "heavy account first in {bagian:.4} of {N}"
    );
}

#[test]
fn berbobot_with_equal_weights_is_an_even_coin() {
    const N: usize = 4_000;
    let rute = [akun(1, 1, 5), akun(2, 1, 5), akun(3, 1, 5)];
    let acak = AcakRuteTetap::baru(aliran(0xDEAD_BEEF_CAFE_F00D, 3 * N));
    let mut pertama = [0usize; 3];
    for _ in 0..N {
        let u = urutkan_rute(StrategiRute::Berbobot, &rute, 0, &acak, None);
        pertama[(u[0].as_u128() - 1) as usize] += 1;
    }
    for hitung in pertama {
        let bagian = hitung as f64 / N as f64;
        assert!(
            (bagian - 1.0 / 3.0).abs() <= 0.03,
            "share {bagian:.4}: {pertama:?}"
        );
    }
}

#[test]
fn berbobot_draws_one_fraction_per_account_in_id_order_so_input_order_does_not_matter() {
    let rute = [akun(1, 1, 2), akun(2, 1, 2), akun(3, 1, 2)];
    let dibalik = [rute[2], rute[0], rute[1]];
    // key_i = u_i^(1/2), drawn for ids 1, 2, 3 in that order: the largest key is first.
    let a = AcakRuteTetap::baru(vec![0.25, 0.81, 0.04]);
    let b = AcakRuteTetap::baru(vec![0.25, 0.81, 0.04]);
    let satu = urutkan_rute(StrategiRute::Berbobot, &rute, 0, &a, None);
    let dua = urutkan_rute(StrategiRute::Berbobot, &dibalik, 0, &b, None);
    assert_eq!(satu, vec![id(2), id(1), id(3)]);
    assert_eq!(satu, dua);
}

#[test]
fn berbobot_weight_beats_a_slightly_better_draw_only_in_proportion() {
    // u = 0.5 for the light account and 0.4 for the heavy one: 0.5^(1/1) = 0.5 < 0.4^(1/10) = 0.912, so the heavy one wins.
    let rute = [akun(1, 1, 1), akun(2, 1, 10)];
    let acak = AcakRuteTetap::baru(vec![0.5, 0.4]);
    assert_eq!(
        urutkan_rute(StrategiRute::Berbobot, &rute, 0, &acak, None),
        vec![id(2), id(1)]
    );
}

#[test]
fn hindari_moves_that_account_last_when_there_is_another_one() {
    let rute = [akun(1, 1, 1), akun(2, 2, 1), akun(3, 3, 1)];
    let acak = AcakRuteTetap::baru(vec![0.9, 0.5, 0.1]);
    assert_eq!(
        urutkan_rute(StrategiRute::Urutan, &rute, 0, &TanpaAcak, Some(id(1))),
        vec![id(2), id(3), id(1)]
    );
    assert_eq!(
        urutkan_rute(StrategiRute::RoundRobin, &rute, 0, &TanpaAcak, Some(id(1))),
        vec![id(2), id(3), id(1)]
    );
    let berbobot = urutkan_rute(StrategiRute::Berbobot, &rute, 0, &acak, Some(id(1)));
    assert_eq!(berbobot.last(), Some(&id(1)));
    assert_eq!(berbobot.len(), 3);
    // an account that is not in the list changes nothing
    assert_eq!(
        urutkan_rute(StrategiRute::Urutan, &rute, 0, &TanpaAcak, Some(id(99))),
        urutkan_rute(StrategiRute::Urutan, &rute, 0, &TanpaAcak, None)
    );
}

#[test]
fn hindari_keeps_the_order_of_the_others() {
    let rute = [akun(1, 1, 1), akun(2, 1, 1), akun(3, 1, 1), akun(4, 1, 1)];
    assert_eq!(
        urutkan_rute(StrategiRute::Urutan, &rute, 0, &TanpaAcak, Some(id(2))),
        vec![id(1), id(3), id(4), id(2)]
    );
}

#[test]
fn hindari_does_nothing_with_a_single_route() {
    let rute = [akun(7, 1, 1)];
    for s in SEMUA {
        let acak = AcakRuteTetap::baru(vec![0.5]);
        assert_eq!(
            urutkan_rute(s, &rute, 3, &acak, Some(id(7))),
            vec![id(7)],
            "{s:?}"
        );
    }
}

#[test]
fn one_route_is_returned_for_every_strategy_and_empty_gives_empty() {
    let rute = [akun(5, 4, 9)];
    for s in SEMUA {
        let acak = AcakRuteTetap::baru(vec![0.3]);
        assert_eq!(
            urutkan_rute(s, &rute, 12, &acak, None),
            vec![id(5)],
            "{s:?}"
        );
        assert!(urutkan_rute(s, &[], 12, &acak, None).is_empty(), "{s:?}");
        assert!(
            urutkan_rute(s, &[], 0, &acak, Some(id(5))).is_empty(),
            "{s:?}"
        );
    }
}

#[test]
fn berbobot_takes_no_draw_for_zero_or_one_route() {
    // TanpaAcak panics when asked: a single route needs no randomness.
    assert_eq!(
        urutkan_rute(
            StrategiRute::Berbobot,
            &[akun(1, 1, 1)],
            0,
            &TanpaAcak,
            None
        ),
        vec![id(1)]
    );
    assert!(urutkan_rute(StrategiRute::Berbobot, &[], 0, &TanpaAcak, None).is_empty());
}

#[test]
fn a_weight_outside_its_range_cannot_break_the_order() {
    // The database refuses these (1..=1000), but the function must still return every account once.
    let rute = [akun(1, 1, 0), akun(2, 1, -5), akun(3, 1, i16::MAX)];
    let acak = AcakRuteTetap::baru(vec![0.5, 0.5, 0.5]);
    let u = urutkan_rute(StrategiRute::Berbobot, &rute, 0, &acak, None);
    assert_eq!(u.iter().collect::<HashSet<_>>().len(), 3);
}

#[test]
fn the_fixed_source_cycles_through_its_values() {
    let acak = AcakRuteTetap::baru(vec![0.1, 0.2]);
    let v: Vec<f64> = (0..5).map(|_| acak.pecahan()).collect();
    assert_eq!(v, vec![0.1, 0.2, 0.1, 0.2, 0.1]);
    assert_eq!(
        AcakRuteTetap::baru(vec![]).pecahan(),
        1.0,
        "an empty source does not panic"
    );
}

#[test]
fn the_production_source_stays_in_the_open_closed_unit_interval() {
    let acak = AcakRuteAwsLc;
    let mut berbeda = HashSet::new();
    for _ in 0..2_000 {
        let p = acak.pecahan();
        assert!(p > 0.0 && p <= 1.0, "{p}");
        berbeda.insert(p.to_bits());
    }
    assert!(
        berbeda.len() > 1_900,
        "draws repeat: {} distinct of 2000",
        berbeda.len()
    );
}

#[test]
fn the_cursor_counts_per_downstream_pool_starting_at_zero() {
    let kursor = KursorRute::baru();
    let (a, b) = (id(0xA), id(0xB));
    assert_eq!(
        (kursor.ambil(a), kursor.ambil(a), kursor.ambil(a)),
        (0, 1, 2)
    );
    assert_eq!(
        kursor.ambil(b),
        0,
        "another downstream pool has its own counter"
    );
    assert_eq!(kursor.ambil(a), 3);
    assert_eq!(kursor.ambil(b), 1);
    assert_eq!(
        KursorRute::baru().ambil(a),
        0,
        "a new cursor starts again at zero"
    );
}

#[test]
fn the_cursor_is_safe_to_share_between_threads() {
    let kursor = std::sync::Arc::new(KursorRute::baru());
    let pool = id(1);
    let mut kerja = Vec::new();
    for _ in 0..8 {
        let k = std::sync::Arc::clone(&kursor);
        kerja.push(std::thread::spawn(move || {
            (0..500).map(|_| k.ambil(pool)).collect::<Vec<u64>>()
        }));
    }
    let mut semua: Vec<u64> = kerja
        .into_iter()
        .flat_map(|h| h.join().expect("thread"))
        .collect();
    semua.sort_unstable();
    assert_eq!(
        semua,
        (0..4_000).collect::<Vec<u64>>(),
        "every value is handed out exactly once"
    );
}

fn rute_acak() -> impl Strategy<Value = Vec<RuteAkun>> {
    prop::collection::vec((any::<u128>(), any::<i16>(), any::<i16>()), 0..12)
        .prop_map(|v| v.into_iter().map(|(n, p, b)| akun(n, p, b)).collect())
}

proptest! {
    /// Whatever the strategy, the cursor and the draws, the output holds every input account exactly once.
    #[test]
    fn the_output_is_always_a_permutation_of_the_input(
        rute in rute_acak(),
        kursor in any::<u64>(),
        strategi in 0usize..3,
        hindari in prop::option::of(any::<u128>()),
        nilai in prop::collection::vec(0.0f64..=1.0, 0..24),
    ) {
        let acak = AcakRuteTetap::baru(nilai);
        let hasil = urutkan_rute(SEMUA[strategi], &rute, kursor, &acak, hindari.map(id));
        let mut diharapkan: Vec<Uuid> = rute.iter().map(|r| r.upstream_pool_id).collect();
        let mut sebenarnya = hasil.clone();
        diharapkan.sort_unstable();
        sebenarnya.sort_unstable();
        prop_assert_eq!(sebenarnya, diharapkan);
    }

    /// An avoided account is last whenever there is more than one account and it is one of them.
    #[test]
    fn the_avoided_account_is_last_when_there_is_another(
        rute in rute_acak(),
        kursor in any::<u64>(),
        strategi in 0usize..3,
        nilai in prop::collection::vec(0.0f64..=1.0, 1..24),
    ) {
        prop_assume!(rute.len() > 1);
        let hindari = rute[0].upstream_pool_id;
        let acak = AcakRuteTetap::baru(nilai);
        let hasil = urutkan_rute(SEMUA[strategi], &rute, kursor, &acak, Some(hindari));
        prop_assert_eq!(hasil.last().copied(), Some(hindari));
    }
}
