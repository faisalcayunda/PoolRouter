# Admin user management in the UI and API: design

Status: backend implemented in f2e1453 (API, migration `20261120000001`, shared `kelola_pengguna` path for the CLI and the API); the Users screen in the frontend is not committed yet (no `frontend/src/features/pengguna`). The sections below keep the design wording; the "Implemented" notes record where the code differs. Source: architect read-only design of 2026-11-18. Owner goal: use the CLI less. Depends on the MFA/SSO work (docs/superpowers/specs/2026-11-17-mfa-optional-and-sso-design.md, ADR-0011) and on the relaxed A-02 (ADR-0012): a single platform_admin may grant any role to any user, so there is no approval queue.

## Premises in the brief that were wrong or not yet in the tree

1. `kelola_pengguna.rs` is not ready for an API despite its header (lines 3-4): the actor is looked up by username (:222-240) and so is the target (:250-261); audit rows always write `sumber_ip`/`sesi` = "cli" (:390-391, :799-800); `daftar` has no MFA, SSO or `berlaku_sampai` and is N+1 (:808-830); `beri_peran` needs `Environment` (:562) which `AdminState` lacks (sesi.rs:53-72). The core must be refactored, in the same file the A-02 change edits.
2. The relaxed A-02 is not in the tree yet: `periksa_pemberian` still enforces the approver (:533-543) and the CHECK `peran_pemisahan_tugas` still exists (config.sql:44-50). Assumed: the approver disappears, `disetujui_oleh` is always NULL, the variants `PeranDiriSendiri`/`PenyetujuWajib`/`PenyetujuTidakSah` are removed (the error mapping is an exhaustive `match`, so a wrong assumption fails to compile).
3. There is no password change or reset anywhere (no `UPDATE ... password_hash` in src/, not even in the CLI).
4. The shell knows one role: `me.rs:87` orders by role and `peranShell` takes the first (AppRoot.tsx:19-21). A platform_admin who is also auditor is shown as auditor and loses the platform_admin-only Users screen, which matters now that self-grant is allowed.
5. Stale documents: `openapi/DESIGN.md` has no section 8 and line 107 says "not in the API"; `admin-api.yaml` still has `MeMfa.wajib` (:3909) and "each user has one role" (:4103); ADR-0003 :238-239 ("no user routes").

Conventions followed: English plural resource paths with Indonesian action segments (`/clients/{id}/nonaktifkan`), Indonesian field names, camelCase operationIds.

## Operations under /admin/v1 (platform_admin only)

Every write calls `periksa_mfa_segar` (as allowlist.rs:69; it only applies to a user who has TOTP); update the step-up list in `openapi/DESIGN.md:132` and the comment at gerbang.rs:217-219. Auditors get no read access (they already see `ubah_peran` through `searchAuditAkses`).

| operationId | Method, path | Body | Success |
|---|---|---|---|
| listUsers | GET /users | none | 200 `PenggunaAdmin[]` ordered by username |
| getUser | GET /users/{id} | none | 200; 404 |
| createUser | POST /users | `{username, client_id?, peran?: [{peran, berlaku_sampai?}], alasan}` | 201 `{pengguna, password_sementara}` |
| resetUserPassword | POST /users/{id}/password/reset | `{alasan}` | 200 `{password_sementara}` |
| grantUserRole | POST /users/{id}/peran | `{peran, berlaku_sampai?, alasan}` | 200 `PenggunaAdmin` |
| revokeUserRole | POST /users/{id}/peran/{peran}/cabut | `{alasan}` | 200 |
| nonaktifkanUser / aktifkanUser | POST /users/{id}/nonaktifkan or aktifkan | `{alasan}` | 200 |
| resetUserMfa | POST /users/{id}/mfa/reset | `{alasan}` | 204 |
| unlinkUserSso | POST /users/{id}/sso/lepas | `{alasan}` | 204 |
| linkUserSso | PUT /users/{id}/sso | `{subjek, alasan}` | 200; still deferred and not in the API. The OIDC module exists now (eff4c2f: `getMetodeAuth` returns `sso: true` when an issuer is configured), but the operation waits for Platform's answer to request #10 (how an admin learns a user's `sub`). Until then links are made by the CLI (`pengguna tautkan-sso`) or by the owner (`tautkanSsoMandiri`) |
| gantiPasswordMandiri | POST /auth/me/password | `{password_lama, password_baru}` | 204; every role |

`PenggunaAdmin` (`additionalProperties: false`): `pengguna_id`, `username`, `aktif`, `client_id|null`, `client_nama|null`, `peran[{peran, berlaku_sampai|null, diberikan_at}]`, `mfa{status: tidak_ada|tertunda|aktif}`, `sso{tertaut, ditautkan_at|null}`, `ganti_password_wajib`, `dibuat_at`. Hashes and the raw `subjek` never leave. No pagination (tens of users, ADR-0003:35, same as `listClients`); filters in the UI; a later `?kursor` is not breaking.

Error mapping of `GalatKelola`: actor missing/inactive/not admin (race after `masuk`) 403 `akses_ditolak`; `TargetTidakAda` 404; `UsernameDipakai` 422 `{username, sudah_dipakai}`; `UsernameTidakValid` 422 `{username, format}`; `ClientTidakAda` 422 `{client_id, tidak_ditemukan}`; `ClientOwnerTanpaClient` 422 `{peran, butuh_client}`; `BerlakuSampaiWajib/Lewat` 422; `Alasan` 422 `{alasan, rentang}`; password rejected 422 `{password_baru}`; `PeranSudahAda/TidakAda`, `StatusSama`, `MfaTidakAda` 409 `pengguna_keadaan_tidak_cocok`; `NonaktifkanDiriSendiri`, `PelakuSamaDenganTarget`, new `CabutAdminDiriSendiri` 409 `aksi_diri_sendiri_dilarang`; `AdminTerakhir` 409 `admin_terakhir`; audit/database/MFA/hash failures 503; flag `ganti_password_wajib` still true (checked in `masuk`) 403 `ganti_password_diperlukan`. Four new problem codes: each needs `ProblemKodeAdmin` + `ALL`, an anchor in docs/masalah.md (the test `masalah_anchors` fails otherwise), and id/en copy. `sso_subjek_dipakai` only when linking lands.

Audit: no new `chk_aksi` value needed. Create: `audit_konfigurasi admin_user buat` (:498-510); grant/revoke: `ubah_peran` + `konfigurasi ubah` (:601-613, :650-662); activate/deactivate: `ubah_peran` + `aktifkan`/`nonaktifkan` (:742-766); MFA reset: `reset_mfa` with target (:795-801); admin password reset: `konfigurasi ubah {password:"direset", ganti_password_wajib:true}`; own password change: `konfigurasi ubah {password:"diganti"}` with a server-written reason (precedent allowlist.rs:92); SSO: `lepas_sso`/`tautkan_sso` with `target_pengguna_id`, without `subjek`. Every row from the API carries the real `sumber_ip` and `sesi_id`.

## Password of a new user

The server generates a random 20 character base32 password (about 100 bits, passes the 15 character minimum in password.rs:29), hashes it with `hash_password` (:273), returns it once in the body (already `no-store`, sesi.rs:332-335), never logs or audits it, and the UI shows it through `OnceSecretDialog` (OnceSecretDialog.tsx:8-13). New column `admin_user.ganti_password_wajib` (`pr_admin_api` already has UPDATE, grants.sql:116). Enforcement in `masuk`: while the flag is true every operation answers 403 except `gantiPasswordMandiri`; `getMe`/`getSesi`/`logout` do not pass through `masuk` and keep working; login.rs is untouched. `gantiPasswordMandiri` verifies the old password with `cocok` (login.rs:175) under the per-username limiter bucket, checks the policy, deletes other sessions, keeps this one. Size M. An admin who types a password knows it forever (same as the CLI today); an invitation link needs a public endpoint plus a mail channel that does not exist (L, out of scope).

## What an admin may not do

Already enforced by the service: deactivate self (:722), remove the last active platform_admin (:637-639, :732-734, serialized by `kunci_admin_aktif` :270), reset own MFA (:788 + `chk_audit_reset_beda`). Added: revoke own `platform_admin`; admin-path password reset, MFA reset or SSO unlink of the own account (those live on `/keamanan`). No delete user, no rename, the client cannot change after creation.

Implemented: these self-action bans apply to the API path only (`Jejak::batasi_diri_sendiri`, answer 409 `aksi_diri_sendiri_dilarang`). The CLI shares the same service but stays the break-glass path: it is bound only by the last-active-admin guard (`admin_terakhir`), which over HTTP is reachable only when the acting admin's own `platform_admin` grant has a `berlaku_sampai` (old data: new grants of `platform_admin` with an end date are refused, and the guard counts only grants without one).

Implemented: the forced password change is enforced in the admin gate (`gerbang.rs`, `masuk`), before the role check and without an audit row. While `ganti_password_wajib` is true every operation answers 403 `ganti_password_diperlukan` except `gantiPasswordMandiri`, `getMe`, `getSesi`, `perpanjangSesi`, `updatePreferensi`, `getMetodeAuth` and `logout`. The step-up list grew by the eight write operations here (24 in total with SSO linking); see `backend/openapi/DESIGN.md` sections 3.1 and 3.1a.

Deploy order: migration `20261120000001_admin_user_ganti_password_wajib` adds the column and must run before the new binary, because `SesiStore` reads `ganti_password_wajib` when it issues and when it loads a session. Rollback script: `backend/db/rollback/20261120000001_admin_user_ganti_password_wajib.down.sql`.

Sessions: today every session of the target is deleted (:597, :648, :740, :794). Roles are re-read per request (gerbang.rs:75), so for target = actor use `cabut_sesi(.., kecuali: Some(sesi_ini))`, otherwise a platform_admin who grants themselves a role is logged out.

## Frontend

- Routes `/pengguna` and `/pengguna/{id}` (routes.tsx; `DETAIL_BASE`/`DETAIL` in nav.ts:194-203; create is a dialog so `hasNew: false`). Nav group `compliance`, item "Pengguna dan peran", `roles: ['platform_admin']`, new icon `manageAccounts`; the screen also uses the `Forbidden` guard like AllowlistScreen.tsx:199,233.
- Required in this task: `peranShell` becomes a priority order (`platform_admin` first), one line plus a test at client-screens.test.tsx:143; a role switcher goes to the backlog.
- List: username search, filter chips per role and status, role `StatusLabel` (add "until date"), MFA status, a warning chip "Kata sandi sementara"; an SSO column only when `getMetodeAuth.sso` is true (no placeholder, DESIGN.md:451). Create dialog: username, client `Select` (optional, hint for client_owner), reason, then `OnceSecretDialog`, then the detail page. Detail: cards Peran (revoke, "Beri peran"), Akun, Keamanan (Reset MFA when status is not `tidak_ada`, Reset kata sandi, SSO), Status; for the own account the buttons become a link to Keamanan. Grant dialog: role `Select` (held roles hidden; client_owner disabled with the reason), optional `DatePicker` (auditor: "Wajib di PoC"), reason. Destructive actions state the consequence first (PRODUCT.md:60); MFA reset text: "MFA, kode pemulihan, dan semua sesi {username} dihapus; ia masuk dengan kata sandi lalu bisa mendaftar ulang dari Keamanan akun". Forced password change: `AppRoot` shows that screen instead of the shell while `Me.ganti_password_wajib` is true.
- New `UserActionDialog` following K20Dialog.tsx:44-111 (`ReasonDialog` does not fit: auditor default copy :131,139, filled button instead of destructive :156). States: skeleton, `QueryError` with retry, empty-by-filter ("Tidak ada pengguna yang cocok" plus reset), forbidden; 409 `pengguna_keadaan_tidak_cocok` reloads. 390 px: card rows with `data-label` (AllowlistScreen.tsx:368), 44 px touch targets (DESIGN.md:352).
- Tests: vitest `tests/pengguna-screens.test.tsx`, nav/crumbs, `peranShell`; visual and axe for `v3-pengguna{,-detail,-beri-peran,-reset-mfa,-sandi-sementara}` and `v3-ganti-sandi` at 1440 and 390 (`visual.spec.ts:588`, `screens-axe.spec.ts`).

## Files, collisions, order

New: `webserver/src/admin/pengguna.rs`, `webserver/tests/admin_pengguna_pg.rs`, migration for `ganti_password_wajib` + rollback + DB test, `frontend/src/features/pengguna/*`. Backend tests: each operation and its rows with the real IP and session; wrong role 403 plus `akses_ditolak` row; foreign Origin 403 without a row; a bad body still loses to the gate; two parallel revocations of the last platform_admin give 409 `admin_terakhir`; self-grant keeps this session; no password in logs; 403 `ganti_password_diperlukan`; `mfa_diperlukan`; 404 and 400.

Collisions: `kelola_pengguna.rs`, `cli/src/lib.rs`, `cli/tests/cli_pg.rs` with the A-02 agent (refactor to a `Jejak` with id/IP/session, target by id, `kecuali_sesi`, password reset/change); `sesi.rs` (routes, `env` in `AdminState`), `gerbang.rs` (flag check in `masuk`, step-up list), `sesi_store.rs`, `me.rs`, `mfa_mandiri.rs` with the MFA work; `api/admin.rs`, `api/problem.rs`, `admin/mod.rs`, `admin-api.yaml`, `docs/masalah.md`, `openapi/DESIGN.md` with both; `schema.gen.ts`, `client.ts`, i18n id/en + `resources.d.ts`, `AppRoot.tsx`, `nav.ts`, `routes.tsx` with the MFA frontend phase; `login.rs` and `config.rs` deliberately untouched.

| # | Work | Size |
|---|---|---|
| 0 | Wait for the MFA and A-02 commits | blocking |
| 1 | ADR revision plus contract in DESIGN.md | S |
| 2 | Migration for the flag | S |
| 3 | Core refactor plus CLI plus tests | M |
| 4 | Handlers, password change, gate, tests | M-L |
| 5 | `make openapi` then `make gen-api`, once | S |
| 6 | Frontend screens, `peranShell`, vitest | L |
| 7 | E2E visual and axe | M |
| 8 | `linkUserSso` after OIDC and Platform request #10 | S |

About 9 to 10 person-days.

## Top risks and defaults

1. A stolen platform_admin session can grant any role (relaxed SoD): step-up on every write, review through `searchAuditAkses`, a metric alert on `ubah_peran` goes to the backlog.
2. A platform_admin loses the Users screen after granting themselves another role: `peranShell` priority order now, switcher later.
3. A temporary password is known to the admin and never expires: forced change at first login plus the list chip; no TTL, accepted.
4. Merge conflicts with the A-02 and MFA agents: start after both are committed, one OpenAPI regeneration point.
5. Locking everyone out: `kunci_admin_aktif` stays, guard against revoking the own platform_admin, a concurrency test in the pg suite; the CLI stays the emergency path with the unproven `--oleh`, documented.
