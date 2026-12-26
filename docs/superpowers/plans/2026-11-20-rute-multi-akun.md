# Multi-account Routing Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One provider can have several accounts (one upstream pool each). PoolRouter picks an account per request for sync and async, using a strategy chosen per downstream pool (`urutan`, `round_robin`, `berbobot`). It skips accounts whose tracked quota or rate is exhausted, accounts resting after a provider 429, accounts whose breaker is open after 401/403 or repeated 5xx/timeouts, and accounts an admin switched off. Each account may override provider secrets; the first targets carry keys in the URL query (Google Maps `key=`, Mapbox `access_token=`). Deactivating one account moves its waiting requests to another active account.

**Architecture:** A pure selector in `core::rute` orders the active routes of a downstream pool. Callers ask each account in that order for a token, and the first grant wins. Account health lives in Redis (`pr:sehat:{<pool>}`) and is enforced inside new token and intake scripts (`kuota_ambil_token_rute.lua`, `kuota_intake_rute.lua`), assembled from the existing `kerangka` with a health hook. That makes the half-open probe atomic with the token grant. The dispatcher becomes a per-request loop. Async intake records which account holds the request's `antre` in `request.antre_upstream_pool_id`, which closes the latent intake/dispatch mismatch (ADR-0014 F-10). K-20 on an account re-homes requests when the pool has another active route (ADR D14). Downstream pools with one active route keep the F0 scripts and code path (R-1).

**Tech Stack:** Rust workspace (`core`, `adapter-provider`, `controller`, `worker`, `webserver`), PostgreSQL migrations plus `backend/db/test` SQL tests, Redis Lua assembled by `scripts/rakit-lua.sh` and tested by `uji_lua.py`, React console (`frontend/`, vitest), utoipa-generated `admin-api.yaml`, hand-kept `downstream-api.yaml` behind the oasdiff gate.

**ADR:** `docs/adr/0014-rute-multi-akun.md`, status Diterima (owner, 2026-11-20). Decisions D1-D14; facts F-1 to F-22; invariants I-2, I-4, EN-04, R-1, R-2, R-3. Citations refer to HEAD `2e76358`.

## Global Constraints

- **R-1 is the regression contract.** Every existing test must pass unchanged, except the K-20 tests that task 14 changes on purpose. A downstream pool with one active route must issue the same Redis scripts in the same order and get the same answers and rows as HEAD `2e76358`. Each hot-path task adds one equivalence test for that.
- **I-2.** An attempt holds exactly one token, from the account it calls. That account's counters (`attempts`, slot, retry budget) are the ones charged.
- **R-3.** No new downstream problem codes and no new `request` status, reason, or history `alasan` values. The only downstream contract change is the description of `Retry-After` on 503 `layanan_tidak_tersedia` (task 8).
- F0 and F1 Lua scripts are not edited. New behaviour lives in new scripts and new `potongan` chunks. `make -C backend lua-rakit-check` must pass.
- No secret value in any log line, error message, audit row, metric label, Redis key, or admin response. Keys travel in the URL query, so `Rakitan.kabel_url` and any rendered URL must never reach `tracing`, error strings, metrics, or Redis (ADR D2 butir 10).
- Migrations are additive and ship with a rollback in `backend/db/rollback/`. No `UPDATE` of `request` or log rows in a migration. Recreated functions follow the repo's `REVOKE EXECUTE ... FROM PUBLIC` rule (commit `3a85152`).
- **The admin API opens multi-route last (ADR D13).** Tasks 8-14 change the runtime while the admin API still enforces one route (`webserver/src/admin/pool.rs` 874-876). Their tests build multi-route fixtures with SQL (`INSERT INTO downstream_pool_rute`). Task 15 lifts the one-route rule and lands only after tasks 8-14 are accepted.
- Git actions are not part of any task. They follow the owner's current rules for this repository.
- Review budget: two rounds in total, one reviewer per round. Add a security reviewer only for tasks 6 and 7 (secrets).

## Proof Budget

Per task: write the listed failing tests first and see them fail for the stated reason. Then make them pass, plus the owning crate's suite (`cargo test -p <crate>`) and the lane that runs the test (`uji-pg`, `uji-pg-worker`, `uji-redis`, `uji-lua`, `db-test`, or `pnpm -C frontend test`). The task is done when those pass once on an idle machine. At the end, run once: `make -C backend test-rust db-test uji-pg uji-pg-worker uji-lua uji-redis`, `pnpm -C frontend test`, and the oasdiff gate. No repeat runs, soak, or load. Statistical tests use a seeded RNG, a fixed N, and a tolerance recorded in the PR. A test still flaky after two attempts is reported with its suspected cause.

## Review Focus

The five riskiest failure modes. Reviewers check these first.

1. **Quota double-spend or mis-charge across accounts (I-2).** Watch for two live slots for the *same* attempt member, an attempt counted on A's `attempts` while calling B, or sync failover that never releases A's slot. Check: every path from `ambil_token_rute` to the call goes through one `upstream_pool_id`; the worker builds `KonteksKuota` from `r.upstream_pool_id` (`worker/src/handler.rs` 363-373); sync failover takes B's token for member `<id>:2`, completes log 1, then releases A's member `<id>:1`. Proven by tasks 10 and 13.
2. **Request stuck, starved, wrongly closed, or sent to a deactivated account.** Watch for:
   - a downstream pool blocked for the round because its *first* account refused;
   - a retry still pinned to its old account;
   - `RetryBudgetHabis` blocking the whole downstream pool instead of one request;
   - the new candidate SQL dropping `request_dispatch_idx` (ARC-229);
   - a K-20 re-homed request closed by the sweeper while another active route exists;
   - the worker CAS passing for an inactive account once the gate function is conditioned.
   Proven by task 10 (open account skipped, retry re-homed, EXPLAIN check) and task 14 (sweeper, CAS predicate, race path).
3. **Thundering herd at half-open.** Watch for more than one probe per account under concurrent callers (webserver replicas plus the dispatcher), a probe never freed after its worker dies, all accounts reopening on the same tick after a provider-wide outage, or a late success from before the opening closing the breaker. Proven by task 4 (concurrent probe test, slot-expiry release) and task 3 (late-success rule, jitter bounds).
4. **Secret leak through logs or swapped envelopes.** Watch for override values or the rendered URL (it carries `key=` and `access_token=`) in `tracing` output, `RenderError`, error strings, the `response_payload` mask built from the global map instead of the merged one, audit `nilai_baru`, the list endpoint, or Redis. Also check that a ciphertext copied between two accounts' rows still opens (AAD not bound). Proven by task 6 (echo masked, swapped ciphertext refused, tracing capture including the URL) and task 7 (responses carry names and versions only; sealing uses `aad_upstream_pool`).
5. **`antre` booking drift and rebuild mismatch, the original F-10.** Watch for an `antre` increment on one account with the decrement on another and no move, the move published after the worker could claim, rebuild, sweeper, and metrics using different attribution, a single-route pool getting a booking move, or a K-20 re-home that leaves `antre` on the wrong account. Proven by tasks 9, 10, and 14 (rebuild equals live counters after mixed intake, dispatch, retry, expiry, re-home).

---

### Task 1: F2 schema migration

**Files:**
- Create: `backend/migrations/20261126000001_f2_rute_multi_akun.sql`, `backend/db/rollback/20261126000001_f2_rute_multi_akun.down.sql`, `backend/db/test/95_f2_rute.sql`
- Modify: `backend/db/test/run.sh` (only if it lists test files explicitly), `backend/crates/core/tests/skema_pg.rs`

**Interfaces (SQL):**
- `downstream_pool.strategi_rute text NOT NULL DEFAULT 'urutan'` with CHECK `('urutan','round_robin','berbobot')`.
- `downstream_pool_rute.prioritas_rute smallint NOT NULL DEFAULT 1` (1..100), `bobot smallint NOT NULL DEFAULT 1` (1..1000), `aktif boolean NOT NULL DEFAULT true`.
- `request.antre_upstream_pool_id uuid REFERENCES upstream_pool`, CHECKs `chk_antre_async` (`mode = 'async' OR antre_upstream_pool_id IS NULL`) and `chk_antre_rejected` (`status <> 'rejected' OR antre_upstream_pool_id IS NULL`), index `request_antre_upool_idx ... WHERE status IN ('queued','dispatched')`.
- Table `upstream_pool_secret` (PK `(upstream_pool_id, nama_secret)`, FK `nama_secret → provider_secret ON DELETE RESTRICT`, envelope columns and length CHECKs copied from `20261105000003_f4_secret_global.sql` 33-42).
- `audit_konfigurasi_entitas_jenis_check` recreated with `'upstream_pool_secret'` added to the list in `20261105000003` 50-53.
- `fn_rute_provider_cocok(p_downstream_pool_id uuid) RETURNS boolean` and deferred constraint trigger `tg_rute_satu_provider` on `downstream_pool_rute`, `upstream_pool (provider_id)`, `downstream_endpoint (provider_id, downstream_pool_id)`. It enforces only when the downstream pool has two or more routes (ADR D1 butir 6). A `DO` block reports existing violations with `RAISE NOTICE` and does not abort.
- `konfigurasi_platform` keys and defaults from ADR-0014 D3 butir 4, with trigger `tg_konfigurasi_rute` enforcing the ranges (same shape as `tg_konfigurasi_f1`).

- [ ] **Step 1: Write failing tests** in `95_f2_rute.sql` and `skema_pg.rs`:
  - an existing route row reads back `prioritas_rute = 1, bobot = 1, aktif = true`, and an existing pool reads `strategi_rute = 'urutan'`;
  - adding a second route whose upstream pool has another provider is rejected at commit;
  - an endpoint moved to a two-route pool whose routes use another provider is rejected;
  - a single-route pool whose upstream provider differs from its endpoint's provider can still be edited (R-1);
  - a sync row with `antre_upstream_pool_id` set is rejected, and so is a rejected row with it set;
  - `DELETE FROM provider_secret` for a name with an override fails;
  - `audit_konfigurasi` accepts `entitas_jenis = 'upstream_pool_secret'`;
  - `akun_ambang_gagal_beruntun = 0` is rejected;
  - the migration on a fixture with a cross-provider two-route pool completes and emits the NOTICE.
- [ ] **Step 2:** Write the migration and the rollback. The rollback restores the F4 audit CHECK.
- [ ] **Step 3: Check:** `make -C backend db-test` (including the rollback lane) and `make -C backend uji-pg` for `skema_pg`.

### Task 2: Pure route selector

**Files:**
- Create: `backend/crates/core/src/rute/mod.rs`, `backend/crates/core/src/rute/pemilih.rs`, `backend/crates/core/tests/rute_pemilih.rs`
- Modify: `backend/crates/core/src/lib.rs`

**Interfaces:**
```rust
pub enum StrategiRute { Urutan, RoundRobin, Berbobot }
impl StrategiRute { pub fn dari_kolom(s: &str) -> Option<Self>; pub fn sebagai_kolom(self) -> &'static str; }
pub struct RuteAkun { pub upstream_pool_id: Uuid, pub prioritas_rute: i16, pub bobot: i16 }
pub trait SumberAcakRute: Send + Sync { fn pecahan(&self) -> f64; } // in (0, 1]
pub struct AcakRuteAwsLc;            // production, aws-lc-rs
pub struct AcakRuteTetap(pub Vec<f64>); // tests
pub struct KursorRute;               // per-process counter per downstream pool
impl KursorRute { pub fn baru() -> Self; pub fn ambil(&self, downstream_pool_id: Uuid) -> u64; }
pub fn urutkan_rute(strategi: StrategiRute, rute: &[RuteAkun], kursor: u64,
                    acak: &dyn SumberAcakRute, hindari: Option<Uuid>) -> Vec<Uuid>;
```

- [ ] **Step 1: Write failing tests** in `rute_pemilih.rs`:
  - `urutan` sorts by `(prioritas_rute, upstream_pool_id)`, and ties fall back to id order;
  - `round_robin` with cursor 0..n yields each account first exactly once;
  - `berbobot` with weights 3:1 and a seeded `AcakRuteTetap` sequence of N = 4,000 puts the heavy account first at a share within the recorded tolerance;
  - `hindari` moves that account last only when n > 1;
  - one route returns that route for every strategy; empty input returns an empty vec;
  - property (proptest, already a dev-dependency of `core`): the output is always a permutation of the input.
- [ ] **Step 2:** Implement. No I/O and no clock.
- [ ] **Step 3: Check:** `cargo test -p poolrouter-core --test rute_pemilih` and `cargo test -p poolrouter-core`.

### Task 3: Health model and `sehat_catat.lua`

**Files:**
- Create: `backend/crates/core/src/rute/sehat.rs`, `backend/crates/core/src/kuota/lua/sehat_catat.lua` (plus its `rakitan/` output via `make -C backend lua-rakit`)
- Modify: `backend/crates/core/src/kuota/store.rs` (trait, `KuotaRedis`, script table), `backend/crates/core/src/kuota/lua/uji_lua.py`, `backend/crates/core/tests/kuota_store_redis.rs`, `backend/crates/worker/tests/handler_pg.rs` (its `KuotaStore` wrapper at about line 1199 gains the new methods)

**Interfaces:**
```rust
pub enum HasilSehat { Ok, RateLimit { retry_after: Option<Duration> }, KuotaProvider, Auth, GagalSementara, Netral }
pub fn kelas_sehat(error_class: Option<ErrorClass>, retry_after: Option<Duration>) -> HasilSehat;
pub enum KeadaanAkun { Tertutup, Istirahat, Terbuka, SetengahTerbuka }
pub struct StatusSehat { pub keadaan: KeadaanAkun, pub sampai: Option<DateTime<Utc>>, pub alasan: Option<&'static str>, pub gagal_beruntun: u32 }
pub struct TransisiSehat { pub ke: KeadaanAkun, pub sebab: &'static str }
pub struct KonfigurasiSehat { /* the seven D3 butir 4 values */ }
impl KonfigurasiSehat { pub fn bawaan() -> Self; }
pub struct CacheKonfigurasiSehat; // reads konfigurasi_platform, 30 s TTL
impl CacheKonfigurasiSehat { pub async fn baca(&self, db: &PgPool) -> KonfigurasiSehat; }
// KuotaStore:
fn catat_sehat(&self, pool_id: &str, member: &str, hasil: &HasilSehat,
               konf: &KonfigurasiSehat, jitter_permil: u32) -> impl Future<Output = Result<Option<TransisiSehat>, GalatStore>> + Send;
fn baca_sehat(&self, pool_id: &str) -> impl Future<Output = Result<StatusSehat, GalatStore>> + Send;
fn hapus_sehat(&self, pool_id: &str) -> impl Future<Output = Result<(), GalatStore>> + Send;
```
`jitter_permil` is in 800..=1200 and comes from aws-lc-rs in the caller. The KEYS are `pr:siap` and `pr:sehat:{<pool>}`.

- [ ] **Step 1: Write failing tests:**
  - `kelas_sehat` table test covering every `ErrorClass` (ADR D3 butir 3);
  - `uji_lua.py` cases: 429 with Retry-After 7 s rests for 7 s; Retry-After above the max is clamped; 401 opens at once; 4 failures stay closed and the 5th opens; a probe failure doubles the duration up to the max; a probe success deletes the key; a late success while `terbuka` changes nothing; `netral` from a probe closes; the TTL follows D3 butir 5; a run_id mismatch returns `belum_siap`;
  - `kuota_store_redis.rs`: the round trip through `catat_sehat` and `baca_sehat` returns the transitions above.
- [ ] **Step 2:** Implement the script and the store methods.
- [ ] **Step 3: Check:** `make -C backend uji-lua uji-redis` and `cargo test -p poolrouter-core`.

### Task 4: Health-gated token and intake scripts

**Files:**
- Create: `backend/crates/core/src/kuota/lua/potongan/sehat.lua`, `backend/crates/core/src/kuota/lua/kuota_ambil_token_rute.lua`, `backend/crates/core/src/kuota/lua/kuota_intake_rute.lua` (plus `rakitan/` outputs)
- Modify: `backend/crates/core/src/kuota/lua/potongan/kerangka.lua` (two optional hooks, `gerbang_sehat` before the F0 gates and `catat_probe` in the write step; `nil` keeps F0), `backend/crates/core/src/kuota/store.rs`, `backend/crates/core/src/kuota/lua/uji_lua.py`, `backend/crates/core/tests/kuota_store_redis.rs`, `backend/crates/controller/src/dispatcher.rs` and `backend/crates/webserver/src/api/downstream_sesi.rs` (only the new enum arms; see below)

**Interfaces:**
```rust
pub enum HasilToken { /* existing */ AkunIstirahat(StatusToken) }
pub enum HasilIntake { /* existing */ AkunTerbuka { tunggu_mikro: i64 } }
pub struct HasilTokenRute { pub hasil: HasilToken, pub probe: bool }
fn ambil_token_rute(&self, ctx: &KonteksKuota, p: &PermintaanToken)
                    -> impl Future<Output = Result<HasilTokenRute, GalatStore>> + Send;
fn intake_rute(&self, ctx: &KonteksKuota, sync: bool, client_id: &str)
               -> impl Future<Output = Result<HasilIntake, GalatStore>> + Send;
```
No budget stage is assembled into the `_rute` token script (ADR D12; backlog). `AkunTerbuka` leaves `antre` untouched. The new enum arms are mapped like `RateLimit`: in `putuskan_token` they fall under `Berhenti`, and in `ambil_token_sync` they are a waitable refusal. No single-route path can receive them.

- [ ] **Step 1: Write failing tests:**
  - `uji_lua.py` pair test: with no `pr:sehat` key, `kuota_ambil_token_rute` and `kuota_ambil_token` give identical replies and identical key writes over the existing F0 case table (and the same for `kuota_intake_rute` and `kuota_intake`);
  - `istirahat` and `terbuka` before `s` reply `akun_istirahat` with `tunggu_mikro = s - now` and touch no TAT or slot;
  - after `s`, exactly one of 50 concurrent `EVALSHA` calls gets `probe = true` and the rest get `akun_istirahat`;
  - when the probe's slot score is in the past, the next call becomes the probe;
  - `kuota_intake_rute` refuses only `terbuka` (reply `akun_terbuka`, no `INCR antre`), not `istirahat`.
- [ ] **Step 2:** Implement the hooks and scripts. Run `make -C backend lua-rakit`.
- [ ] **Step 3: Check:** `make -C backend uji-lua uji-redis lua-rakit-check` and `cargo test --workspace`.

### Task 5: Capture `Retry-After` from the provider

**Files:**
- Modify: `backend/crates/adapter-provider/src/hasil.rs` (`ResponsMentah.retry_after`, `Akhir.retry_after`), `backend/crates/adapter-provider/src/client.rs` (`kirim`, 393-412), `backend/crates/worker/src/upstream.rs` (`panggil`, 137; it delegates to `kirim`), every struct literal of `ResponsMentah` in tests (`worker/src/keputusan.rs` tests, `worker/tests/*`, `adapter-provider/tests/*`)
- Test: `backend/crates/adapter-provider/tests/client.rs`, `backend/crates/adapter-provider/tests/respons.rs`

**Interfaces:**
```rust
pub struct ResponsMentah { pub status: u16, pub body: Vec<u8>, pub retry_after: Option<Duration> }
pub fn baca_retry_after(nilai: Option<&http::HeaderValue>, sekarang: SystemTime) -> Option<Duration>;
// delta-seconds or HTTP-date; read only for 429 and 503; anything else None
pub struct Akhir { /* existing */ pub retry_after: Option<Duration> }
```

- [ ] **Step 1: Write failing tests:** `Retry-After: 12` on a 429 yields 12 s; an HTTP-date 30 s ahead yields 30 s (±1 s); garbage or a negative value yields `None`; a 200 with the header yields `None`; `nilai_hasil` carries the value into `Akhir`.
- [ ] **Step 2:** Implement in `kirim`; the worker gets it through `panggil`.
- [ ] **Step 3: Check:** `cargo test -p poolrouter-adapter-provider` and `cargo test -p poolrouter-worker`.

### Task 6: Secret overrides, sealing and resolution

Security reviewer.

**Files:**
- Create: `backend/crates/core/src/secret_akun.rs`
- Modify: `backend/crates/core/src/secret.rs` (AAD helper), `backend/crates/core/src/lib.rs`, `backend/crates/worker/src/handler.rs` (`buka_secret` delegates and takes the request's `upstream_pool_id`), `backend/crates/webserver/src/downstream/pemanggil.rs` (`PanggilanProvider.upstream_pool_id`; the secret source at 381 takes it; `payload_respons` at 289 gets the merged map), `backend/crates/webserver/src/api/downstream_sesi.rs` (passes `rute.upstream_pool_id`)
- Test: `backend/crates/worker/tests/handler_pg.rs`, `backend/crates/webserver/tests/downstream_permintaan_pg.rs`

**Interfaces:**
```rust
pub fn aad_upstream_pool(upstream_pool_id: Uuid, nama: &str) -> String; // "upstream_pool:<id>:<nama>"
pub async fn buka_secret_akun(db: &PgPool, brankas: &Brankas, upstream_pool_id: Uuid,
                              nama: &[String]) -> Result<BTreeMap<String, String>, GalatSecretAkun>;
pub enum GalatSecretAkun { Db(String), Hilang(String), TidakTerbuka { nama: String, ditimpa: bool } }
// Display names the secret and the upstream pool id, never a value.
```
One SQL statement: override rows for `(upstream_pool_id, nama = ANY($2))`, else global rows, using `DISTINCT ON (nama)` with override first. Override envelopes are opened with `Amplop.nama = aad_upstream_pool(..)` (the AAD) and keyed back to the plain name in the result map.

- [ ] **Step 1: Write failing tests:**
  - worker: an account with an override renders the override value into the wire URL query (`?key=`); an account without one gets the global value;
  - an override ciphertext copied to a second account's row fails with `TidakTerbuka`: the message is acked as a config error, with no `transaction_log` row and no `attempts` increment;
  - a provider body echoing the override value is masked in `response_payload`, and `request_payload.url` shows the secret marker, not the value;
  - a `tracing` capture of the whole flow, including a connection-refused upstream, contains neither the value nor the rendered URL;
  - sync: the same first three cases through `submit_sync`.
- [ ] **Step 2:** Implement. Keep the single query in `core` so worker and webserver cannot diverge.
- [ ] **Step 3: Check:** `make -C backend uji-pg uji-pg-worker`.

### Task 7: Admin API for account name, secret overrides, and health read

Security reviewer.

**Files:**
- Create: `backend/crates/webserver/src/admin/upstream_secret.rs`
- Modify: `backend/crates/webserver/src/admin/pool.rs` (`nama` in create and update; update keeps the old name when absent), `backend/crates/webserver/src/admin/secret.rs` (`deleteSecret` 409 also when overridden), `backend/crates/webserver/src/admin/mod.rs` (routes), `backend/crates/webserver/src/admin/gerbang.rs` (step-up doc list), `backend/crates/webserver/src/api/admin.rs` (types and paths; `UpstreamPool` at 850-893), `backend/openapi/admin-api.yaml` (regenerated), `backend/openapi/DESIGN.md`
- Test: `backend/crates/webserver/tests/admin_secret_pg.rs`, `backend/crates/webserver/tests/admin_pool_pg.rs`

**Interfaces (operations):**
- `GET /admin/v1/upstream-pools/{id}/secrets` `listUpstreamPoolSecrets` → `UpstreamPoolSecretDaftar { ditimpa: Vec<UpstreamPoolSecret { nama_secret, secret_versi, diubah_at }>, dirujuk_template: Vec<String> }` (platform_admin).
- `PUT /admin/v1/upstream-pools/{id}/secrets/{nama}` `putUpstreamPoolSecret`, body `SecretNilai` (same as `putSecret`); seals with `Brankas::enkripsi(&aad_upstream_pool(id, nama), ..)`; 422 `tidak_ada` when the global name does not exist; step-up; audit `upstream_pool_secret`; calls `hapus_sehat(id)` best-effort.
- `DELETE /admin/v1/upstream-pools/{id}/secrets/{nama}` `deleteUpstreamPoolSecret`; step-up; audit; `hapus_sehat(id)`.
- `GET /admin/v1/upstream-pools/{id}/kesehatan` `getUpstreamPoolKesehatan` → `KesehatanUpstreamPool { keadaan, sampai, alasan, gagal_beruntun }` (platform_admin, operator; 503 when Redis is unavailable).
- `UpstreamPoolConfig.nama: Option<String>` (1..=200, unique → 422 `sudah_dipakai`); `UpstreamPool.nama: String`.

- [ ] **Step 1: Write failing tests:**
  - put, list, and delete round trip: the list and audit rows carry names and versions only (assert the value string is absent from every response body and from `audit_konfigurasi`);
  - the stored envelope opens with `aad_upstream_pool(id, nama)` and does not open with the bare name;
  - a stale MFA stamp gets 403 `mfa_diperlukan` on put and delete;
  - `deleteSecret` of an overridden name gets 409;
  - putting an override resets a seeded `pr:sehat` key;
  - creating an upstream pool with `nama` reads it back; an update without `nama` keeps it; a duplicate name gets 422;
  - the health read maps each `KeadaanAkun`.
- [ ] **Step 2:** Implement, then regenerate the OpenAPI (`make openapi` per `DESIGN.md`) and run the oasdiff gate (additive only).
- [ ] **Step 3: Check:** `make -C backend uji-pg`, `cargo test -p poolrouter-webserver` (including `api/tests.rs`), and oasdiff.

### Task 8: Sync account selection before the call

Fixtures: multi-route pools are inserted with SQL (the admin API still enforces one route).

**Files:**
- Modify: `backend/crates/webserver/src/downstream/permintaan.rs` (route SQL at 469-511 reads `r.aktif`, `prioritas_rute`, `bobot`, `d.strategi_rute`; `PoolRute` and `RantaiEndpoint` gain the fields), `backend/crates/webserver/src/downstream/kuota_gerbang.rs` (`GerbangKuota::{intake_rute, token_rute}`; `FakeKuota` gets per-pool scripted answers), `backend/crates/webserver/src/api/downstream_sesi.rs` (new `pilih_akun_sync` replaces `ambil_kuota_intake` plus `ambil_token_sync` on the sync path), `backend/crates/webserver/src/downstream/layers.rs` (`ApiError::unavailable_setelah`), `backend/openapi/downstream-api.yaml` (503 `Retry-After` description at 185 and 498)
- Create: `backend/crates/core/src/rute/metrik.rs` (counter `poolrouter_sync_tanpa_akun_total`)
- Test: `backend/crates/webserver/tests/downstream_operasi.rs`, `backend/crates/webserver/tests/downstream_permintaan_pg.rs`, `backend/crates/webserver/src/downstream/layers.rs` (unit)

**Interfaces:**
```rust
pub enum PeranRute { Utama, Limpahan, Probe }
enum KelasTolak { Kuota, Kesehatan, Laju }
enum HasilPilihSync { Dapat { rute: PoolRute, peran: PeranRute }, Tolak(Jawaban), Layanan503 { retry_after: u64 } }
async fn pilih_akun_sync(op: &OperasiDownstream, klien: SesiKlien, rantai: &RantaiEndpoint,
                         request_id: Uuid, sekarang: DateTime<Utc>, kecuali: Option<Uuid>,
                         nomor: i64, boleh_tunggu: bool) -> HasilPilihSync;
fn jawaban_tanpa_akun(tolak: &[(KelasTolak, u64 /* detik pulih */)]) -> HasilPilihSync; // pure
impl ApiError { pub fn unavailable_setelah(detik: u64) -> Self; } // unavailable() keeps 5 s for Redis
pub fn sync_tanpa_akun(downstream_pool_id: Uuid, kode: &'static str);
```
Multi-route uses `intake_rute` and `token_rute`; single-route uses `intake` and `token` (R-1). Intake results are cached per account within the request. The shared wait budget is `tunggu_token_sync`. `jawaban_tanpa_akun` applies ADR D6 butir 2: all `Kuota` → 429 `kuota_habis`; else any `Laju` → 429 `porsi_sync_habis`; else 503 `layanan_tidak_tersedia`. `Retry-After` is the soonest recovery over all refusals, at least 1. The 503 writes no `request` row and takes no rejection-limiter token, like the Redis 503.

- [ ] **Step 1: Write failing tests:**
  - `jawaban_tanpa_akun` table test: all kuota; kuota + kesehatan; kesehatan only; laju + kesehatan; laju + kuota; and `Retry-After` = the minimum in each case;
  - `unavailable_setelah(42)` carries `Retry-After: 42`, and the existing `unavailable_has_fixed_retry_after_five` test stays green;
  - fake, single route: the counts of `intake` and `token` calls and the answers equal HEAD for granted, `KuotaHabis` at intake, `KuotaHabis` at token, and rate wait then grant;
  - fake, two routes: A refuses with `KuotaHabis`, so B is called and `peran = Limpahan`;
  - fake: A `AkunIstirahat` (30 s) and B `AkunTerbuka` (10 s) give 503 `layanan_tidak_tersedia` with `Retry-After: 10` and no row;
  - fake: both quota-exhausted give 429 `kuota_habis` with the smaller `Retry-After`;
  - PG: the transaction_log row and `request.upstream_pool_id` name B.
- [ ] **Step 2:** Implement, and update the two 503 descriptions in `downstream-api.yaml`.
- [ ] **Step 3: Check:** `cargo test -p poolrouter-webserver`, `make -C backend uji-pg`, and oasdiff (description-only change).

### Task 9: Async intake booking and one attribution fragment

Fixtures: multi-route pools inserted with SQL.

**Files:**
- Modify: `backend/crates/webserver/src/api/downstream_sesi.rs` (`enqueue_async` uses the selector order, keeps the account that passed), `backend/crates/webserver/src/downstream/permintaan.rs` (`Antrean.antre_upstream_pool_id`; INSERT at 645-652), `backend/crates/core/src/kuota/sumber_pg.rs` (`SQL_RUTE_PERTAMA` adds `rt.aktif`; `sql_pool_antre()` becomes `COALESCE(r.upstream_pool_id, r.antre_upstream_pool_id, <first route>)`)
- Test: `backend/crates/webserver/tests/downstream_permintaan_pg.rs`, `backend/crates/controller/tests/sumber_pg_rebuild.rs`, `backend/crates/controller/tests/penyapu_pg.rs`, `backend/crates/controller/tests/metrik_platform_pg.rs`

**Interfaces:**
```rust
async fn pilih_booking_async(op: &OperasiDownstream, klien: SesiKlien, rantai: &RantaiEndpoint,
                             sekarang: DateTime<Utc>) -> Result<Uuid, Option<u64>>;
// pass 1: intake_rute in selector order; pass 2 (only if pass 1 had AkunTerbuka): F0 intake on those accounts
pub fn sql_pool_antre() -> String; // same name, new body
```
Async intake never rejects for health (ADR D7 butir 1). It answers 429 `kuota_habis` only when every account refuses for quota.

- [ ] **Step 1: Write failing tests:**
  - with A full and B open, the queued row has `antre_upstream_pool_id = B` and `pr:antre:{B}` was raised. At HEAD the row has no booking and rebuild attributes it to A: this is the F-10 reproduction;
  - with A `terbuka` and B having quota, the booking is B; with A and B both `terbuka`, the request is still accepted (202) and booked on A through pass 2;
  - rebuild after that state writes `antre` to the booked account;
  - expiring the request through the sweeper lowers the booked account;
  - the queue-depth metric attributes it to the booked account;
  - a single-route pool books its only route and every count equals HEAD.
- [ ] **Step 2:** Implement.
- [ ] **Step 3: Check:** `make -C backend uji-pg`.

### Task 10: Dispatcher, one account per request

Fixtures: multi-route pools inserted with SQL.

**Files:**
- Modify: `backend/crates/controller/src/dispatcher.rs` (new candidate SQL, round loop, blocking sets, booking move, signature), `backend/crates/controller/src/main.rs` or the caller of `jalankan_loop_dispatcher` (passes `AcakRuteAwsLc` and `KursorRute`)
- Test: `backend/crates/controller/tests/dispatcher_pg.rs`

**Interfaces:**
```rust
pub fn sql_calon_rute() -> String; // $1 blocked downstream pools uuid[], $2 now, $3 skipped requests uuid[]
pub enum KeputusanToken { Kirim, Lewati, BlokirAkun }
pub fn putuskan_token(hasil: &HasilToken, attempt_count: i32) -> KeputusanToken;
pub struct PemilihDispatch<'a> { pub acak: &'a dyn SumberAcakRute, pub kursor: &'a KursorRute }
pub async fn jalankan_putaran<K: KuotaStore, P: JobPublisher>(db: &PgPool, kuota: &K, publisher: &P,
    jeda: &dyn SumberJeda, pemilih: &PemilihDispatch<'_>, konf: &KonfigurasiPutaran,
    sekarang: DateTime<Utc>) -> Result<RingkasanPutaran, String>;
```
Rules (ADR D7 butir 2-3):
- account-wide refusals (`AnggaranHabis` included, as HEAD `Berhenti`) and reaching the `batas_per_pool` cap give `BlokirAkun`;
- `RetryBudgetHabis` on every account gives `Lewati` for that request only;
- inactive accounts (`u.aktif = false` or `r.aktif = false`) are never candidates.

On a grant: the CAS sets `upstream_pool_id`, then commit, then `ubah_antre(old, -1)` and `ubah_antre(new, +1)` when they differ, then publish to `nama_antrean_upstream(new)`, then the K-05 delay of the new account.

- [ ] **Step 1: Write failing tests:**
  - the existing single-route tests in `dispatcher_pg.rs` pass unchanged;
  - F-10: a request booked on B while A has no quota is dispatched through B in the first round (at HEAD it stays `queued`);
  - `urutan`: A takes requests until its rate refuses, then the overflow goes to B in the same round;
  - an A in `terbuka` is skipped and the downstream pool is not blocked;
  - a retry whose previous account was A goes to B (anti-affinity);
  - `RetryBudgetHabis` on all accounts skips only that request;
  - two downstream pools sharing A keep global `prioritas_efektif` order;
  - the booking move happens before publish: a test publisher asserts that `pr:antre:{B}` is already raised at publish time;
  - `EXPLAIN` of `sql_calon_rute` uses `request_dispatch_idx`.
- [ ] **Step 2:** Implement.
- [ ] **Step 3: Check:** `make -C backend uji-pg` (controller tests) and `cargo test -p poolrouter-controller`.

### Task 11: Record health from every returned call

**Files:**
- Modify: `backend/crates/worker/src/handler.rs` (after `upstream_attempt`, around 490-494), `backend/crates/webserver/src/api/downstream_sesi.rs` (spawned task, around 1150-1158), `backend/crates/webserver/src/downstream/kuota_gerbang.rs` (`catat_sehat` in the seam), `backend/crates/core/src/rute/metrik.rs` (transition counter)
- Test: `backend/crates/worker/tests/handler_pg.rs`, `backend/crates/webserver/tests/downstream_permintaan_pg.rs`

**Interfaces:**
```rust
pub fn akun_transisi(upstream_pool_id: Uuid, t: &TransisiSehat); // poolrouter_akun_transisi_total
async fn catat_sehat(&self, pool: &str, member: &str, akhir: &Akhir); // worker; 250 ms, best-effort
```

- [ ] **Step 1: Write failing tests:**
  - a stub provider answering 429 with `Retry-After: 5` leaves `pr:sehat:{A}` in `istirahat` for 5 s;
  - 401 opens A; five 503s open A; a success resets the counter;
  - a reconciler-closed attempt records nothing;
  - a single-route pool's request outcomes (status, log, `attempts`) are identical with and without a pre-seeded `terbuka` key.
- [ ] **Step 2:** Implement.
- [ ] **Step 3: Check:** `make -C backend uji-pg uji-pg-worker`.

### Task 12: Conditional retry for account-level refusals (async)

**Files:**
- Modify: `backend/crates/core/src/retry.rs` (`putuskan_rute`; `putuskan` unchanged), `backend/crates/worker/src/keputusan.rs` (`status_final` gains `ada_rute_lain`), `backend/crates/worker/src/handler.rs` (`SQL_BACA` adds `ada_rute_lain`: another route with `r.aktif AND u.aktif`)
- Test: `backend/crates/worker/src/keputusan.rs` (unit), `backend/crates/core/src/retry.rs` (unit), `backend/crates/worker/tests/handler_pg.rs`

**Interfaces:**
```rust
impl KebijakanBackoff {
  pub fn putuskan_rute(&self, kelas: ErrorClass, ada_rute_lain: bool, nomor: u32,
                       sekarang: DateTime<Utc>, ttl: DateTime<Utc>, acak: &dyn SumberAcakBackoff) -> KeputusanRetry;
}
pub fn status_final(akhir: &Akhir, kebijakan: &KebijakanBackoff, nomor: u32, sekarang: DateTime<Utc>,
                    ttl: DateTime<Utc>, acak: &dyn SumberAcakBackoff, ada_rute_lain: bool) -> StatusFinal;
```

- [ ] **Step 1: Write failing tests:**
  - `auth_ditolak` with `ada_rute_lain = true` and n < batas gives `Antre`; with `false` it gives `Gagal("provider_error_permanen")` (as HEAD);
  - `kuota_provider_habis` behaves the same way;
  - the R-03 table test for `putuskan` is untouched;
  - PG: 401 on A with B active ends `queued`, and the next dispatch goes to B.
- [ ] **Step 2:** Implement.
- [ ] **Step 3: Check:** `cargo test -p poolrouter-core -p poolrouter-worker` and `make -C backend uji-pg-worker`.

### Task 13: Sync failover once after an explicit refusal

**Files:**
- Modify: `backend/crates/webserver/src/downstream/permintaan.rs` (new `lanjut_sync`), `backend/crates/webserver/src/api/downstream_sesi.rs` (after the first call: `pilih_akun_sync(kecuali = A, nomor = 2, boleh_tunggu = false)` for B's token, `siapkan` for B, `lanjut_sync`, then release A's slot, `tambah` on B, call B, `selesai_sync`)
- Test: `backend/crates/webserver/tests/downstream_permintaan_pg.rs`, `backend/crates/controller/tests/reconciler_pg.rs`

**Interfaces:**
```rust
pub struct LanjutSync { pub request_id: Uuid, pub kode_lama: Uuid, pub hasil_lama: HasilPanggilan,
  pub responded_at_lama: DateTime<Utc>, pub duration_ms_lama: i32, pub response_payload_lama: Option<Value>,
  pub kode_baru: Uuid, pub upstream_pool_id_baru: Uuid, pub requested_at_baru: DateTime<Utc>,
  pub request_payload_baru: Option<Value> }
fn lanjut_sync(&self, klien: SesiKlien, l: LanjutSync) -> Fut<'_, Hasil<TulisSync>>;
// one tx: complete log 1 (WHERE status_akses IS NULL), insert log 2 (attempt_no 2),
// UPDATE request SET attempt_count = 2, upstream_pool_id = $B WHERE status = 'in_flight' AND attempt_count = 1
```
Eligible classes are `rate_limit_provider`, `auth_ditolak`, and `kuota_provider_habis`, and only with two or more active routes. Deadline: the first account's `timeout_total_upstream_detik`; the second call's limit is what remains of it. Slot order (ADR D8 butir 2): B's token first, then `lanjut_sync`, then release A, so a slot is released only after its log row is complete. If B grants no token, finish with attempt 1 through `selesai_sync` as today.

- [ ] **Step 1: Write failing tests:**
  - A answers 429 and B succeeds: HTTP 200, two log rows (A then B), `attempt_count = 2`, `request.upstream_pool_id = B`, both accounts' `attempts` raised by one, and A's member `<id>:1` released only after log 1 is complete;
  - A times out: no second attempt;
  - single route with a 429: same as HEAD (one attempt, `failed`);
  - B refuses its token: the outcome equals HEAD for attempt 1;
  - the reconciler closes a stuck attempt 2 as `timeout_sync` using the open log of attempt 2.
- [ ] **Step 2:** Implement.
- [ ] **Step 3: Check:** `make -C backend uji-pg`.

### Task 14: K-20 deactivation moves requests to another account

Fixtures: multi-route pools inserted with SQL.

**Files:**
- Create: `backend/migrations/20261126000002_f2_k20_pindah_akun.sql`, `backend/db/rollback/20261126000002_f2_k20_pindah_akun.down.sql`, `backend/db/test/96_f2_k20_pindah.sql`
- Modify: `backend/crates/worker/src/handler.rs` (`SQL_CAS` at 128-132 gains the active-account predicate; `gerbang` at 605-653 gains the re-home branch), `backend/crates/webserver/src/admin/k20.rs` (reads the new columns at 96 and 115), `backend/crates/webserver/src/api/admin.rs` (preview and deactivate response types gain `akan_dipindah` and `jumlah_dipindah`), `backend/openapi/admin-api.yaml` (regenerated), `backend/crates/controller/src/penyapu.rs` (no logic change expected; covered by the conditioned gate at 146-175)
- Test: `backend/crates/webserver/tests/admin_k20_pg.rs`, `backend/crates/worker/tests/handler_pg.rs`, `backend/crates/controller/tests/penyapu_pg.rs`

**Interfaces (SQL and Rust):**
- `audit_konfigurasi.jumlah_dipindah integer NULL CHECK (jumlah_dipindah IS NULL OR (jumlah_dipindah >= 0 AND entitas_jenis = 'upstream_pool'))`.
- `fn_upstream_bisa_pindah(p_request_id uuid) RETURNS boolean`: the request's upstream pool is inactive, and its downstream pool has another route with `r.aktif AND u.aktif`.
- `fn_entitas_nonaktif_pertama`: `CREATE OR REPLACE`, same signature; step 5 (`functions.sql` 62-64) applies only when `NOT fn_upstream_bisa_pindah`.
- `fn_nonaktifkan_entitas` → returns `(jumlah_cancelled, jumlah_failed, jumlah_dipindah)`. It is dropped and recreated because the return type changes. For `upstream_pool`, each request that can move is not closed: `dispatched` becomes `queued` with a history row (`alasan = 'pool_nonaktif'`, `objek_pemicu_id = p_id`, aktor = admin); `queued` is left as is. Both are counted in `jumlah_dipindah`.
- `fn_pratinjau_nonaktif` → returns `(akan_cancelled, akan_failed, akan_dipindah, dihitung_at)`. It is dropped and recreated.
- Worker: `const SQL_GERBANG_PINDAH: &str` (`dispatched → queued` CAS on `attempt_count`, plus history with aktor `worker`), then `antre_naik(A)` and `lepas`.

- [ ] **Step 1: Write failing tests:**
  - SQL: pool with A and B; deactivating A leaves a queued retry on A untouched and moves a dispatched request to `queued`, with `jumlah_dipindah = 2` and zero cancelled or failed;
  - the same with B inactive gives the HEAD behaviour (cancelled or failed);
  - the preview numbers equal the action numbers;
  - `audit_konfigurasi.jumlah_dipindah` is set only for `upstream_pool`;
  - penyapu: a queued request on inactive A with active B is not closed in a sweep;
  - worker: a message for a request dispatched to A, with A deactivated between klaim and CAS, ends `queued` with no `transaction_log` row and no call to A, and `pr:antre:{A}` is back to its pre-claim value;
  - dispatcher (re-run of the task 10 harness): the moved request is next dispatched through B;
  - single-route pool: deactivating its only upstream gives exactly the HEAD outcome.
- [ ] **Step 2:** Implement, regenerate the OpenAPI, run oasdiff (additive response fields).
- [ ] **Step 3: Check:** `make -C backend db-test uji-pg uji-pg-worker`.

### Task 15: Admin API for routes and strategy

Starts only after tasks 8-14 are accepted (ADR D13 butir 2). Sequence after task 7 (same files).

**Files:**
- Modify: `backend/crates/webserver/src/admin/pool.rs` (`DOWNSTREAM_WAJIB` at line 109 drops `upstream_pool_ids`; `periksa_downstream`, `tulis_rute` writes N rows, `kelompokkan`, `select_downstream!`), `backend/crates/webserver/src/api/admin.rs` (`RuteConfig`, `Rute`, fields on `DownstreamPoolConfig` at 900 and `DownstreamPool` at 940-954), `backend/crates/webserver/src/api/enums.rs` (`StrategiRute` schema enum), `backend/crates/webserver/src/admin/k20_entitas.rs` (`upstream_aktif_terakhir` respects `r.aktif`), `backend/crates/webserver/src/downstream/konfigurasi_endpoint.rs` (line 89 `EXISTS` respects `r.aktif`), `backend/openapi/admin-api.yaml` (regenerated)
- Test: `backend/crates/webserver/tests/admin_pool_pg.rs`, `backend/crates/webserver/tests/admin_k20_pg.rs`

**Interfaces:**
```rust
pub struct RuteConfig { pub upstream_pool_id: Uuid, pub prioritas_rute: Option<i64>, pub bobot: Option<i64>,
  pub aktif: Option<bool>, pub alokasi_jenis: Option<AlokasiJenis>, pub alokasi_nilai: Option<f64>,
  pub sifat: Option<SifatAlokasi>, pub boleh_pinjam: Option<bool> }
// DownstreamPoolConfig: + strategi_rute: Option<StrategiRute>, + rute: Option<Vec<RuteConfig>>; upstream_pool_ids becomes optional
// DownstreamPool: + strategi_rute, + rute: Vec<Rute>; upstream_pool_ids derived from all routes;
//   with two or more routes the flat alokasi_* are null and boleh_pinjam is true (ADR D11 butir 3)
```
422 codes:
- `tidak_diizinkan` (both shapes sent);
- `jumlah` (0 routes, or more than 10);
- `ganda` (duplicate id);
- `provider_berbeda` (two or more routes only);
- `rentang`;
- `minimal_satu_aktif`;
- `alokasi_multi_rute_belum_didukung` (ADR D12);
- the existing `alokasi_kelebihan`.

- [ ] **Step 1: Write failing tests:**
  - the legacy body (one id plus flat allocation) gives exactly the HEAD response plus the new fields;
  - a body without `upstream_pool_ids` but with `rute` passes the required-fields check;
  - a 3-route body round-trips, and its flat fields are null except `boleh_pinjam = true`;
  - mixing providers on two routes gets 422 `provider_berbeda`; a single route with another provider is still accepted;
  - both shapes together get 422;
  - allocation on a 2-route pool gets 422 `alokasi_multi_rute_belum_didukung`;
  - a soft-off route makes `upstream_aktif_terakhir` warn when it was the last active one;
  - the K-20 preview counts are unchanged by a soft-off.
- [ ] **Step 2:** Implement, regenerate the OpenAPI, run oasdiff.
- [ ] **Step 3: Check:** `make -C backend uji-pg` and oasdiff.

### Task 16: Platform metrics, dashboard, and alert

**Files:**
- Modify: `backend/crates/core/src/rute/metrik.rs` (selection counter and gauges), `backend/crates/controller/src/metrik_platform.rs` (`poolrouter_akun_keadaan`, `poolrouter_rute_akun_tersedia` from `baca_sehat`), `backend/crates/controller/src/dispatcher.rs` and `backend/crates/webserver/src/api/downstream_sesi.rs` (`rute_pilih` on grant), `backend/crates/webserver/src/admin/dasbor.rs` (PromQL consts; names from `upstream_pool.nama`), `deploy/compose/monitoring/aturan.yml` (`PoolRouterSemuaAkunTerbuka`), `backend/openapi/DESIGN.md` (metric catalog)
- Test: `backend/crates/controller/tests/metrik_platform_pg.rs`, `backend/crates/webserver/tests/admin_dashboard_pg.rs`

**Interfaces:**
```rust
pub fn rute_pilih(downstream_pool_id: Uuid, upstream_pool_id: Uuid, peran: PeranRute);
pub fn akun_keadaan(upstream_pool_id: Uuid, keadaan: KeadaanAkun);      // gauge 0/1 per state
pub fn rute_akun_tersedia(downstream_pool_id: Uuid, jumlah: u32);
```

- [ ] **Step 1: Write failing tests:**
  - the rendered exposition contains the five metric names of ADR D10 with UUID or closed-set labels only;
  - a pool with both accounts `terbuka` exports `poolrouter_rute_akun_tersedia 0`;
  - the dashboard panel query parses back per upstream pool and shows `nama`;
  - the alert rule passes `promtool check rules` (if the lane has promtool; otherwise a YAML shape test).
- [ ] **Step 2:** Implement.
- [ ] **Step 3: Check:** `make -C backend uji-pg` and `cargo test -p poolrouter-core -p poolrouter-controller -p poolrouter-webserver`.

### Task 17: Console

Starts after tasks 14 and 15.

**Files:**
- Modify: `frontend/src/api/schema.gen.ts` (regenerated), `frontend/src/features/pool/downstreamForm.ts`, `frontend/src/features/pool/DownstreamFormScreen.tsx`, `frontend/src/features/pool/DownstreamListScreen.tsx`, `frontend/src/features/pool/upstreamForm.ts`, `frontend/src/features/pool/UpstreamFormScreen.tsx`, `frontend/src/features/pool/UpstreamListScreen.tsx`, `frontend/src/features/pool/NonaktifkanDialog.tsx` (third number), `frontend/src/features/pool/alokasi.ts`, `frontend/src/i18n/messages/{id,en}.json`, `frontend/src/i18n/resources.d.ts`
- Create: `frontend/src/features/pool/ruteDraft.ts`, `frontend/src/features/pool/UpstreamSecretTab.tsx`, `frontend/tests/upstream-secret.test.tsx`
- Test: `frontend/tests/pool-screens.test.tsx`, `frontend/tests/alokasi.test.ts`, `frontend/tests/k20-dialog-current-facts.test.tsx`

**Interfaces:**
```ts
export type StrategiRute = 'urutan' | 'round_robin' | 'berbobot';
export interface RuteDraft { upstream_pool_id: string; prioritas_rute: string; bobot: string; aktif: boolean;
  jenis: JenisAlokasi; nilai: string; sifat: SifatAlokasi; boleh_pinjam: boolean }
export interface DownstreamDraft { /* existing minus upstream_pool_id */ strategi: StrategiRute; rute: RuteDraft[] }
export function keBody(d: DownstreamDraft): DownstreamPoolConfig; // always sends `rute` and `strategi_rute`
export function dariPool(p: DownstreamPool): DownstreamDraft;
```
The form always sends the new shape. Allocation inputs are disabled when there are two or more routes (ADR D12). The secret tab never renders a value and only offers "Ganti" and "Hapus".

- [ ] **Step 1: Write failing tests:**
  - editing a HEAD single-route pool and saving sends one route with the same allocation;
  - adding a second route from another provider shows the server's `provider_berbeda` message on the field;
  - the strategy switch shows the priority or the weight column; allocation inputs disable at two routes;
  - the list shows `nama` and the health badge;
  - the deactivate dialog shows the "dipindah" number from the preview;
  - the secret tab lists inherited names, `PUT`s a new value, and never shows it afterwards.
- [ ] **Step 2:** Implement and regenerate the schema types.
- [ ] **Step 3: Check:** `pnpm -C frontend test` and `pnpm -C frontend build`.

### Task 18: Documentation

**Files:**
- Modify: `docs/panduan-konsol/pool.md` (fix lines 6 and 60; strategies; route switch versus K-20 deactivation; the "dipindah" number; account names), `docs/panduan-konsol/provider-dan-secret.md` (per-account override; keys in the URL query, for example `?key={{secret.GMAPS_KEY}}`), `docs/panduan-konsol/pemantauan.md` (health panel and alert), `docs/adr/0006-delta-arsitektur-f1.md` (one-line note at §4 pointing to ADR-0014), `docs/adr/0001-arsitektur-poolrouter.md` (one-line note at §3a pointing to ADR-0014 D14), `docs/adr/0014-rute-multi-akun.md` (implementation notes), `backend/crates/core/src/kuota/sumber_pg.rs` (CW4 comment)

- [ ] **Step 1:** Write the changes. Every UI string quoted must exist in `frontend/src/i18n/messages/id.json`.
- [ ] **Step 2: Check:** a script greps every quoted console string in the three guides against `id.json` and reports zero misses; the docs site builds if it includes these pages.

---

## Backlog (not in this plan; owner decision 2026-11-20)

**F1 allocation on multi-route pools (ADR D12 butir 4).** Assemble `alokasi_anggaran.lua` into `kuota_ambil_token_rute.lua`, and pass `urutan_sumber` per (downstream pool, account). Treat `AnggaranHabis` as "next candidate" and block only the (downstream pool, account) pair in the dispatcher. Use `tambah_attempts_alokasi` in the worker, fill `transaction_log.sumber_anggaran`, and remove the `alokasi_multi_rute_belum_didukung` guard and the console input lock.

**Size:** 18 tasks. Crates touched: `core` (selector, health, Lua, secrets, metrics), `adapter-provider`, `controller`, `worker`, `webserver`; plus two migrations with SQL tests, the downstream contract description, the console, and the guides.
