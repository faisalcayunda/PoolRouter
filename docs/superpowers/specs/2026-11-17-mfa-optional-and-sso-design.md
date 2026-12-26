# Optional self-service TOTP and OIDC SSO for admin login: design

Status: ADR-0011 is the authoritative decision record; this file is the implementation design.

Status: implemented (MFA self-service earlier; SSO in eff4c2f, frontend in 76e9cc2, hardening in e8cea0d; sections below keep the original design wording where it still matches the code, and the notes marked "Implemented" record the differences). Source: architect review of 2026-11-17, owner decisions of the same day. Combines two requests into one login state machine and one ADR (ADR-0011 (docs/adr/0011-mfa-opsional-dan-sso-admin.md)).

## Owner decisions

1. TOTP is optional for every role in every environment, including auditor and platform_admin; it is never mandatory and there is no setting that makes it so. Each user can turn it on from a settings page (QR, confirm code). This replaces K-37 / ADR-0006 section 9 / ADR-0003 line 181.
2. Admin UI login also works through SSO. BGN SSO is Ory Hydra (issuer host auth-sipgn.example.com) with Ory Kratos as identity store. SSO covers admin UI login only; downstream client authentication is untouched.
3. Defaults chosen by the coordinator, to be confirmed: accounts are pre-created and linked to the SSO subject (no auto-provisioning); roles come from the PoolRouter database, not IdP claims; local password login stays as a break-glass path controlled by a flag; the IdP's MFA is NOT trusted unless the ID token proves it.

## Premises in the first brief that were wrong (fix the plan, not the code, first)

- There is no middleware that deactivates roles without MFA. Enforcement is `langkah_mfa` (login.rs:97-125) plus `periksa_guard_mfa` (gerbang.rs:220) in about 11 handler files. It is missing from credential create/revoke/activate and from `searchLog`/`getLogEntry` (log.rs:74,142). `fn_auditor_lihat_transaksi` (functions.sql:337) takes no MFA flag.
- MFA reset does not exist. The CLI only has `mfa kode-daftar`; `Aksi::SEMUA` has 12 values without `reset_mfa*` and `bootstrap_mfa` (they exist only in the CHECK). `pelaku_admin` (kelola_pengguna.rs:222-240) checks the role only. Reset must be built and is blocking for rollout.
- Existing bug that bites once the setting is removed: login.rs:102 returns early when `!mfa_wajib`, so users who already enrolled would stop being asked for the code. Enrolment status must decide the code step, not any flag.
- Other existing bugs on the self-service path: mfa.rs:351 hardcodes `Peran::Auditor` in the `daftar_mfa` audit row; `daftar` (mfa/mod.rs:138-173) has no TTL and `konfirmasi` does not check the age of the pending secret; `konfirmasi` never deletes old recovery codes.
- ADR-0003 line 183 already decided OIDC BFF (T-2) including "button replaces form"; ADR-0011 (docs/adr/0011-mfa-opsional-dan-sso-admin.md) replaces that line, not add a new decision.
- No evidence that Hydra/Kratos enforce or assert a second factor, so SSO counts as the first factor unless `acr`/`amr` is proven by a claim rule. The earlier "trust IdP MFA" default is withdrawn.
- `admin_user.password_hash` is NOT NULL (config.sql:23): SSO-only accounts cannot be represented in v1. Accounts keep a password; the password path is restricted by flag.
- The CA-certificate comment in scripts/e2e-api-asli.sh is stale: Containerfile:47-55 installs a pinned `ca-certificates` and `rustls-platform-verifier` is in the lockfile, so HTTPS to a public-CA issuer works. An internal CA needs `POOLROUTER_OIDC_CA_FILE`.
- `client_secret_post` was observed for one Hydra client with client_credentials; the auth method is per client at registration, so it is a config value and a registration request, not a fact about all of Hydra.
- The admin IP allowlist applies only in `poc` (frontend/deploy/15-poolrouter-prepare.sh:19), prod is not restricted.

## Policy

MFA is never mandatory, in any environment, for any role. The setting `POOLROUTER_MFA_WAJIB` is removed; a non-empty value makes the backend refuse to start. Every user can enrol, disable and regenerate recovery codes for themselves; the out-of-band enrolment-code path (`kode_daftar_mfa`, `mfa kode-daftar`, pre-session `daftar_mfa`) is dead. The guard that only existed to enforce the mandatory rule (`periksa_guard_mfa`) is replaced by the fresh step-up below.

Fresh step-up: for a user who HAS local TOTP, the 15 sensitive operations (originally; the code now enforces 26, see the Implemented note below; the last one, `createArsipRestore`, came with BE-4, and `listArsipRestore` deliberately does not ask for a step-up) `searchLogByNik`, `openPayload`, `exportLogAuditor`, `createCredential`, `aktifkanCredential`, `putSecret`, `deleteSecret`, `rotateWebhookSecret`, `putWebhookAllowlistEntry`, `deleteWebhookAllowlistEntry`, `createProvider`, `updateProvider`, `createEndpoint`, `updateEndpoint`, `setClientEndpoints` require `mfa_terverifikasi_at` within 15 minutes (`periksa_mfa_segar`, 403 `mfa_diperlukan`). A user without TOTP is still allowed (owner decision). Accepted residual risk: an auditor with only a password can open full NIK, payloads and exports (with a reason and an audit trail), and anyone holding the password of an account without TOTP can enrol their own authenticator and lock the owner out until `mfa reset` (finding B1 reopened, mitigated by password re-entry, limiter, audit, alert, reset).

Implemented: the fresh step-up now covers 24 operations: the 15 above, `tautkanSsoMandiri` (linking an IdP identity needs a fresh code for a TOTP user, e8cea0d, security review finding B1, because a stolen session plus the password could otherwise attach an attacker identity that skips the code step through `_MFA_CLAIM`) and the eight user-management writes of f2e1453 (`createUser`, `resetUserPassword`, `grantUserRole`, `revokeUserRole`, `nonaktifkanUser`, `aktifkanUser`, `resetUserMfa`, `unlinkUserSso`). Link mode also sends `prompt=login`, and the link callback fails when the session that started it has ended or is not the account's. Exact list: `backend/openapi/DESIGN.md` section 3.1.

## Backend contract (MFA self-service)

All use the cookie session, `masuk(.., &Peran::SEMUA, ..)`, the Origin check and `no-store`. Inside a session a failure must not be 401 (client.ts:311-316 treats any 401 as session end). New problem codes: `reautentikasi_gagal` (403), `mfa_diperlukan` (403), `mfa_keadaan_tidak_cocok` (409).

| operationId | Method and path | Request | Response |
|---|---|---|---|
| getMe (changed) | GET /admin/v1/auth/me | none | adds `Me.mfa.dikonfirmasi_at` (the constants `wajib` and `kelola_sendiri` are dropped), `Me.metode_login`, `Me.sso.tertaut` |
| mulaiDaftarMfaMandiri | POST /admin/v1/auth/me/mfa/daftar | `{password}` | 200 `{otpauth_uri, rahasia_base32, kedaluwarsa_at}`; 403 reautentikasi_gagal; 409 already active; 429 |
| konfirmasiDaftarMfaMandiri | POST .../me/mfa/daftar/konfirmasi | `{kode_totp}` | 200 `{kode_pemulihan[10]}`; one transaction: active, recovery codes, delete other sessions, stamp this one, audit `daftar_mfa`; 409 none pending or older than 10 minutes |
| nonaktifkanMfaMandiri | POST .../me/mfa/nonaktifkan | `{password, kode or kode_pemulihan}` | 204; one transaction: delete MFA row and recovery codes, delete other sessions, clear stamp, audit `nonaktifkan_mfa` |
| gantiKodePemulihan | POST .../me/mfa/kode-pemulihan | `{password, kode}` | 200 new codes, old ones deleted, audit `ganti_kode_pemulihan` |
| verifikasiMfaSesi (step-up) | POST .../me/mfa/verifikasi | `{kode}` or `{kode_pemulihan}` | 204 and stamp; audit `verifikasi_mfa` on success and failure; 409 if MFA not active |

Compensating controls: password re-entry in the same request (no state between proof and action); one `PembatasLogin` bucket per username (5 checks per 15 minutes) shared by login, the code step and every self-service call; a slot is reserved atomically BEFORE the password or code is verified (Lua script in pembatas.rs), so a 429 can come before any verification; only a full success clears the bucket and a correct password that still owes a code does not; the login itself takes one slot, so a user with TOTP has four code checks left and the fifth is refused; a call that was not a guess (MFA state mismatch) gives its slot back; pending secret lives 10 minutes (checked in the webserver, no other role may touch the MFA tables, 60_f1_roles.sql:217); on enable/disable keep this session row and delete the others (a new session would reset the 8 hour absolute limit); the replay counter `langkah_terakhir` is shared by login, step-up and disable.

Audit: one migration `2026111800000x_admin_auth_sso_mfa.sql` adds to `chk_aksi`: `nonaktifkan_mfa`, `ganti_kode_pemulihan`, `verifikasi_mfa`, `tautkan_sso`, `lepas_sso`; `chk_audit_target_pengguna` is an equality, so put each new value explicitly on one side (`verifikasi_mfa` outside the set, the others inside with target = self or CLI target); self-removal cannot use `reset_mfa` because `chk_audit_reset_beda` requires target different from actor. Also touches frontend `features/audit-akses/aksi.ts`, `enum.aksi_audit.*` labels (id/en, resources.d.ts) and the yaml description of `AuditCariRequest.aksi`. Metric `poolrouter_mfa_perubahan_total{aksi}` (its alert rule only after the monitoring work has landed). CLI: `mfa reset --username --oleh --alasan` (one transaction: delete MFA, recovery codes and the target's sessions, audit `reset_mfa`; it issues no enrolment code), `pengguna tautkan-sso`, and `mfa kode-daftar` is removed together with the pre-session enrolment operations. `reset-mfa-darurat` waits for item 6a.

Existing users: rows `aktif` stay and keep the code step (they may remove it themselves); pending rows are harmless because the TTL rejects them; sessions already stamped stay valid; unused `kode_daftar_mfa` rows expire in 24 hours and the table stays unused (a later migration can drop it); no data migration.

## Login state machine (password and SSO)

First factor is the password (`POST /auth/login`) or SSO (callback). After the active user is found:

```
idp_mfa = method == sso && POOLROUTER_OIDC_MFA_CLAIM rule satisfied
if mfa.status == 'aktif' && !idp_mfa     -> pre-session 'mfa'         (POST /auth/mfa, unchanged)
elif idp_mfa                              -> session, stamp=now, metode=sso
else                                      -> session without stamp
```

Password path flag `POOLROUTER_ADMIN_LOGIN_PASSWORD = semua | platform_admin | mati`; a refused password login still runs the dummy hash and answers the usual 401 `kredensial_salah` (no oracle); config rejects `mati` while the issuer is not configured. Schema: `admin_session.metode_login`, `audit_login.metode`, `fn_catat_login` gets `p_metode`; the raw `sub` is never stored.

## SSO (OIDC, backend for frontend)

- Start: `GET /admin/v1/auth/oidc/mulai?kembali=` (must be a normal navigation: `form-action 'self'` blocks a form POST). Per-IP rate limit, cached discovery (3 s timeout), 256-bit state and nonce, PKCE S256, Redis record `pr:oidc:<sha256(state)>` = {binding hash, nonce, verifier, kembali, mode login|tautkan, pengguna_id?}, TTL 600 s, cookie `__Host-pr_oidc` (Lax, HttpOnly, Secure, reused so several tabs work). `redirect_uri` = `POOLROUTER_UI_ORIGIN` + `/admin/v1/auth/oidc/callback`.
- Callback: GET (a Lax cookie is not sent on a cross-site POST). Rate limit; map the `error` parameter to a closed set and never log `error_description`; GETDEL the record (single use) and compare the binding in constant time; exchange the code (default `client_secret_post`, 5 s); verify the ID token: alg allow-list (RS256, ES256 by config), kid from JWKS, `iss` equals discovery and config, `aud` contains the client id (and `azp` if present), `exp`/`iat`/`nbf` with 60 s leeway and `iat` not older than 10 minutes, nonce, non-empty `sub`. The access token is ignored, so opaque or jwt makes no difference and no introspection is needed.
- JWKS cached in memory (TTL from Cache-Control clamped to 5 min to 1 h; a missing kid refetches single-flight at most once per 60 s); discovery cached 1 h with 24 h stale-if-error. Start and `/readyz` never depend on the IdP (the webserver also serves the downstream API); a down IdP sends the user to `/login?sso=tidak_tersedia`.
- Accounts: table `admin_user_sso(pengguna_id PK FK, issuer, subjek, ditautkan_at, ditautkan_oleh, UNIQUE(issuer, subjek))`; link by CLI or self-service from `/keamanan` (password re-entry then the OIDC flow in `tautkan` mode); no auto-link by email; an unknown subject is a failed `audit_login` row with NULL user and `?sso=akun_tidak_terdaftar`. Roles stay in the database: claims-based roles would trust a Kratos `traits.roles` that is sometimes a scalar, let an IdP admin grant PoolRouter roles without the approver (audit.rs:65-71), and no `ubah_peran` audit exists.
- Logout is local only by default (the Hydra session stays alive, the login page says so and may link to `end_session_endpoint`); session lifetime stays local (30 min idle, 8 h absolute), no refresh token; disabling a user at the IdP does not cut a PoolRouter session for up to 8 h (use the CLI `pengguna nonaktifkan`). SSO-only users have no self-service local TOTP in v1 ("managed by BGN SSO"); re-auth through SSO (`prompt=login`, `max_age=0`, `auth_time`) is a follow-up.
- Config: `POOLROUTER_MFA_WAJIB` is removed and a non-empty value makes the backend refuse to start (a stale `true` would otherwise silently enforce nothing). `POOLROUTER_OIDC_ISSUER` (empty = SSO off), `_CLIENT_ID`, `POOLROUTER_OIDC_CLIENT_SECRET` (a value first, with `_CLIENT_SECRET_FILE` as the fallback, like every other secret; ADR-0013 replaced the earlier rule that refused the by-value form), `_AUTH_METHOD` (client_secret_post | client_secret_basic | private_key_jwt; all three are implemented), `_CLIENT_KEY` (private_key_jwt: PEM private key, a value first with `_CLIENT_KEY_FILE` as the fallback, same rule as the client secret) and `_CLIENT_KEY_ID` (optional `kid` for the assertion), `_ID_TOKEN_ALGS` (default `RS256`, `ES256` allowed), `_SCOPE=openid`, `_SUBJECT_CLAIM=sub` (must be immutable: `email`, `preferred_username`, `name`, `nickname` and `phone_number` are refused at startup, e8cea0d), `_MFA_CLAIM` (optional, one rule: `<claim> contains|equals <value>`), `_CA_FILE` (optional). Egress: allow `auth-sipgn.example.com:443` for the webserver only (ADR-0002:126).
- Lessons from portal-adpem-backend (Go, internal/modules/auth/internal/core): copy the single-use Lax 300 s cookie (handler.go:510-520), tombstones that tell an expired link from a used one (oidc_state.go:39-50), handling `error` before the exchange (246-251), the empty-cookie guard (261-266), the nonce check (300-304), fail closed when the user does not exist (378-383). Avoid: logging raw `error_description` (247-248), logging the NIP (365-366), probing the IdP at every start (196), the PKCE verifier in a cookie, auto-provisioning (359-360), and its single-tab cookie bug (271-276).

## Frontend

- Route `/keamanan` ("Keamanan akun") and an AccountMenu item before the separator (AppShell.tsx:155-177) for all roles; new case in routes.tsx and in the crumbs (nav.ts:247-248 returns not_found for paths outside the nav); update the comments at nav.ts:37 and AppShell.tsx:94-99.
- TOTP status card (chip "Nonaktif" / "Aktif sejak {date}", remaining recovery codes with warning tone at 3 or fewer; actions Aktifkan / Buat ulang kode / Nonaktifkan); SSO card only when SSO is configured (no placeholder).
- Enable flow inline on the page (no modal, so it fits 390 px): `EnrollmentStepper` parameterized (step 1 "Kata sandi"); extract `MfaQrPanel` from MfaQrScreen.tsx:59-129 and share it with login; QR at least 192 px, `on-surface` on `surface-container-lowest`, quiet zone 4; manual key grouped by 4 with copy button and snackbar; static hint that codes rotate every 30 s and a just-used code cannot be reused (no countdown: client clocks drift); show the deadline from `kedaluwarsa_at`. Recovery screen gets a `.txt` download (Blob, URL revoked at once) and a "I saved these codes" checkbox that unlocks Selesai. Disable dialog is destructive (consequence first, PRODUCT.md:60): password plus code with a recovery-code toggle. Hook `useMfaSegar` catches 403 `mfa_diperlukan`, opens the code dialog, retries once.
- Errors: reautentikasi_gagal "Kata sandi atau kode salah."; 429 uses the `Retry-After` copy of LoginScreen.tsx:107-121; 409 "Pendaftaran kedaluwarsa. Mulai lagi."; 503 or network retry; akses_ditolak "Diatur kebijakan, hubungi platform admin." Focus moves to the heading on step change and back to the trigger when a dialog closes; reduced motion respected; one column and full-width buttons at 390.
- RecoveryBanner.tsx:46 switches from `mfa.wajib === true` to `aktif === true` with a "Buat kode baru" action; a once-per-session nudge for platform_admin/auditor without MFA.
- Login: public `GET /admin/v1/auth/metode` returns `{sso: bool, password: semua|platform_admin|mati}`; primary button "Masuk dengan SSO BGN" (an `<a>` styled as a button), a divider, then the password form (folded under "darurat" in mode `platform_admin`); `?sso=` reasons `tidak_tersedia | ditolak_idp | akun_tidak_terdaftar | kedaluwarsa | gagal`; `?langkah=` renders the MFA flow directly; no flash: `/login` calls `getSesi` first and `replace('/')` when a session is alive (AppRoot.tsx:162 currently renders the form without checking).
- E2E: visual and axe for `v3-keamanan-{nonaktif,aktif,sandi,qr,pemulihan,nonaktifkan,segar}` and `v3-login-sso{,-galat}` at 1440 and 390; functional tests with route mocks; one real-browser test against a mock OIDC to prove the Strict session cookie arrives on the first `getMe` after the callback (do not assume it).

## Tests

Backend: new `webserver/tests/admin_mfa_mandiri_pg.rs` and `admin_oidc_pg.rs` (in-process mock issuer: discovery, JWKS, token, test RSA key); update `admin_mfa_pg.rs` (an auditor with TOTP always gets `langkah: mfa`, the regression of login.rs:102; widen the log-leak test at :549 to client secret, ID token, code and state); `core/tests/mfa_store_pg.rs`, `cli/tests/cli_pg.rs`, unit tests in config.rs (a non-empty `POOLROUTER_MFA_WAJIB` refuses to start; the old refusal of `false` in poc/prod is deleted); DB: `55_f1_constraints.sql`, `56_f1_arsip_mfa.sql`, `50_f1_skema.sql` + `kolom-contract.txt`, `60_f1_roles.sql`, rollback in `run.sh`. Frontend (vitest): Keamanan screen, `MfaQrPanel`, recovery download and checkbox, `useMfaSegar` (retry once), RecoveryBanner, LoginScreen (SSO, `?sso=`, `?langkah=`), crumbs, AccountMenu, `aksiLabel`.

## Order of work

| # | Work | Size |
|---|---|---|
| 0 | Registration request to Platform (below), discovery dump, CA, egress, mock OIDC for CI | S internal, external lead time |
| 1 | Commit the uncommitted F1 monitoring work first (collides with config.rs, api/admin.rs, admin-api.yaml, sesi.rs, gerbang.rs) | blocking |
| 2 | ADR-0011 (docs/adr/0011-mfa-opsional-dan-sso-admin.md) plus pointers (done), owner sign-off | S |
| 3 | Combined migration, DB tests, `Aksi`, rollback | M |
| 4 | Core: policy function, `MfaStore`, config (refusal of a stale `POOLROUTER_MFA_WAJIB`, OIDC, password flag), sessions | M |
| 5a/5b/5c | MFA endpoints and fresh guard / CLI `mfa reset`, `tautkan-sso` / OIDC module | M-L / S-M / L, parallel |
| 6 | `make openapi` then `make gen-api`, once, after 5a and 5c | S |
| 7 | Frontend presentational (from step 2 with mock props), wiring after 6 | L |
| 8 | E2E, visual, axe under the heavy lock | M |
| 9 | Runbook, DESIGN.md, compose and lint plumbing | S-M |

Roughly 15 to 18 person-days before review; the auth area deserves a security specialist in the review round.

## Decision record

The decision is recorded in ADR-0011 (docs/adr/0011-mfa-opsional-dan-sso-admin.md), which is authoritative. The draft text that stood here was replaced by that file.

Pointers already added there: ADR-0006 section 9, its table and section 12; ADR-0003 lines 171, 181, 182, 183 and W-1; ADR-0001 T-2; TM-0001 RS-03; docs/runbook/deploy.md. Still to do outside docs/: backend/openapi/DESIGN.md section 3.1 and features/auth/README.md line 18. The K-37 note for the PRD goes to the PRD owner (the PRD is not in the repo).

## Requests to Platform (Hydra), per environment (staging, poc, prod)

1. Confidential client, `grant_types=[authorization_code]`, `response_types=[code]`.
2. Exact redirect URI: `https://<origin>/admin/v1/auth/oidc/callback`.
3. `token_endpoint_auth_method`: `client_secret_post`, or `private_key_jwt` with inline JWKS.
4. Scope `openid`, `skip_consent=true`, subject type public (`sub` = the stable Kratos identity id).
5. Confirm the ID token signing alg and the exact issuer string (trailing slash included).
6. Whether `acr`/`amr` reflect AAL2.
7. `end_session_endpoint` and `post_logout_redirect_uris`.
8. Certificate chain: public CA or BGN internal CA.
9. Egress rule from the webserver to the issuer.
10. How an admin finds a user's `sub` (needed for CLI linking).
11. A test issuer for CI, or accept a mock OIDC in compose.

## Top risks and defaults

1. PA/AU with only a password can be taken over: keep the 15 character minimum, add a metric and alert when MFA is removed, add the nudge banner; an admin IP allowlist in prod is new scope for the owner.
2. An attacker enrols first and locks the owner out (B1): password re-entry, limiter, other sessions revoked, audit; `mfa reset` must exist before rollout.
3. SSO trust boundary: SSO is the first factor, local TOTP still applies, IdP MFA is trusted only after Platform confirms `acr`/`amr`.
4. Collisions with the monitoring work and the `gen-api` order: commit monitoring first, one OpenAPI regeneration point.

Still unverified (needs the real discovery document and one browser test): Hydra defaults (auth method, `acr`/`amr`, `end_session_endpoint`, algs), the issuer's certificate chain, and whether the Strict cookie arrives after the cross-site callback. Alert `admin_mfa_aktif_min` stays as a nudge for now; the 15 minute step-up window can be tuned after auditor feedback.
