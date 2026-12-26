# Plan: secrets by environment variable, first admin from environment, relaxed A-02

Status: implemented (D3 in d106a2c, D1 and D2 in 611abe3; decision records ADR-0012 and ADR-0013). Source: architect read-only plan of 2026-11-18. Three owner decisions of 2026-11-17: (D1) secrets arrive as plain environment variables (the conventional way of portal-adpem-backend) instead of `<NAME>_FILE` only; (D2) the first platform_admin is created from environment variables; (D3) separation of duties A-02 is relaxed (ADR-0012, already written; status there is "not implemented").

## Premises corrected

- ADR-0012 already exists (docs/adr/0012-pemberian-peran-tanpa-penyetuju.md); only a delta is needed. backend/openapi/DESIGN.md has no A-02 text; its only hit is U-14 (`DESIGN.md:336`, `POOLROUTER_JWT_SIGNING_KEY_FILE`), which belongs to D1.
- The root Makefile does not generate secrets; the generators are in scripts/e2e-api-asli.sh:96-106 and .github/workflows/compose-portability.yml:60-66 (CI even writes the JWT key as hex, not PEM).
- 40 files, not 45, depend on file secrets; perf/mock-dukcapil (`MOCK_BODY_FILE`), frontend/Makefile (`E2E_ENV_FILE`) and pr-backup-scheduler.sh/drive.sh (`PR_BACKUP_CLOCK_FILE`) match by accident and stay.
- Only 6 of the 10 DB roles have an env name (config.rs:57-66). The superuser (`db_password`) and `pr_job_balikan`, `pr_job_arsip`, `pr_restore`, `pr_blend` need new names.

## Order, split, size

1. D3 (S-M, about 1 day): independent of env, its hunks are in different functions than the MFA work.
2. D1 (L, 2-3 days): waits until the MFA agent has finished its edits in config.rs, compose.yaml, the env examples and compose-lint.sh.
3. D2 (S, about 0.5 day): needs the by-value loader from D1.

Two implementers once the variable table below is frozen. A (Rust): config.rs, PEM helper, server.rs, bin/migrate.rs and migrasi.rs, plus the Rust code and tests of D3. B (SQL, infra, docs): the D3 migration, rollback and DB tests; compose, lint, env, Makefile, CI, scripts; bootstrap.sh and bootstrap.sql; backup; runbook; ADRs. The only dependency is that compose follows the D1 variable names.

## D3: A-02 relaxed

- core/src/audit.rs:58-64: delete `butuh_persetujuan` and its test (:804-807).
- core/src/admin/kelola_pengguna.rs: delete the A-02 block of `periksa_pemberian` (:533-543), the field `SyaratPemberian.penyetuju`, the variants `PeranDiriSendiri`, `PenyetujuWajib`, `PenyetujuTidakSah` (:74-79) and `PemberianPeran.disetujui_oleh` (:144-146); in `beri_peran` delete :568-571 and the key `disetujui_oleh` of the audit JSON (:610); the seed (:928-932) loses the approver and the orphaned `simpan_peran` parameter goes; update the header comments (:12-16, :45-47) and rewrite the test at :1039-1060.
- Stays: `alasan` mandatory, `ubah_peran` and `audit_konfigurasi` rows, target sessions revoked (`cabut_sesi`), the actor must be an active platform_admin, and the poc rule that an auditor grant needs `berlaku_sampai` (:547; more important now that self-grant is allowed).
- `seed-penyetuju` stays as a second platform_admin (needed to test `mfa reset`, which refuses target = actor, and `AdminTerakhir`); only the approver wiring is removed, so seed counts in tests do not change.
- CLI: remove `--disetujui-oleh` (cli/src/lib.rs:37, 74, 250, 263, 460-467, test :684-702) so it is rejected as an unknown option; cli/tests/cli_pg.rs helper :218-224 and :302-345, :381, :447-463 flip to "self-grant of auditor is accepted and recorded"; cli/tests/cli_urai_pg.rs:68,132.
- New migration `backend/migrations/20261119000001_relax_peran_pemisahan_tugas.sql` (must sort after the MFA agent's `20261118000001`: confirm the number with that agent): `ALTER TABLE admin_user_peran DROP CONSTRAINT peran_pemisahan_tugas;` the column `disetujui_oleh` stays. Rollback `backend/db/rollback/20261119000001_....down.sql`, same pattern as `20261110000001_f1_ambang_alert.down.sql:6-11`: refuse when a row violates the old predicate (config.sql:44-50); with `SET poolrouter.izinkan_peran_tanpa_penyetuju='ya'` the CHECK is re-added `NOT VALID`.
- DB tests: db/test/20_constraints.sql:268-276 (two `t.gagal` become `t.jalan`; the client_owner test at :277 stays); db/test/run.sh gets a rollback block like :194-225 (apply, self-grant, rollback refused, override, re-apply).
- Docs: ADR-0003 section 3.6c (:224, :228, :234) and ADR-0001:660 get pointers to ADR-0012; docs/threat-model/tm-0001-f0.md:51 (TM-20) becomes a residual risk; docs/db/skema-f0.md:51 and backend/README.md (the `--disetujui-oleh` text).
- ADR-0012 delta: status becomes "Diimplementasikan, migrasi 20261119000001"; section 5 notes that `seed-penyetuju` stays; section 6 is corrected: the alert CANNOT be a counter because `beri_peran` only runs inside `backend-cli`, which is never scraped. Replacement: a DB-derived gauge through the controller job `metrik_platform` (pattern of `20261110000002` and `fn_admin_mfa_aktif`), e.g. a SECURITY DEFINER `fn_peran_auditor_diberikan_total()` counting `audit_akses` rows `ubah_peran`/`beri`/`auditor` (append-only, so monotonic), a gauge in platform_metrik.rs and a rule `increase(...[15m]) > 0` with a promtool test in monitoring/aturan.yml. Size S-M; default: a follow-up task.

## D1: secrets by environment variable

Names: value first, `<NAME>_FILE` stays as a fallback (cost almost zero because `Reader::secret` exists).

| Variable | Used by |
|---|---|
| POOLROUTER_DB_OWNER_PASSWORD | migrate, db-bootstrap |
| POOLROUTER_DB_API_PASSWORD, POOLROUTER_DB_ADMIN_API_PASSWORD | webserver (ADMIN_API also cli) |
| POOLROUTER_DB_CONTROLLER_PASSWORD, POOLROUTER_DB_WEBHOOK_PASSWORD | controller |
| POOLROUTER_DB_WORKER_PASSWORD | worker |
| POOLROUTER_REDIS_PASSWORD, POOLROUTER_RABBITMQ_PASSWORD, POOLROUTER_KEK | webserver, controller, worker |
| POOLROUTER_JWT_SIGNING_KEY, POOLROUTER_NIK_HMAC_KEY, POOLROUTER_IDEMPOTENCY_HMAC_KEY, POOLROUTER_OIDC_CLIENT_SECRET | webserver |
| POOLROUTER_SEED_PASSWORD | cli, dev/ci only |
| POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD (+ `_USERNAME`, not a secret) | migrate |
| new: POSTGRES_PASSWORD, POOLROUTER_DB_JOB_BALIKAN_PASSWORD, POOLROUTER_DB_JOB_ARSIP_PASSWORD, POOLROUTER_DB_RESTORE_PASSWORD, POOLROUTER_DB_BLEND_PASSWORD | db-bootstrap (POSTGRES_PASSWORD also postgres) |
| removed: POOLROUTER_SECRETS_DIR and every `secrets:` block | |

Loader (config.rs): delete `reject_secrets_by_value` (:400-413), `SecretByValue` (:191, :209-211) and its tests (:789-810). `secret(name)` takes the value first; if both the value and `_FILE` are set it is refused with `Ditolak{var, "set the value or <NAME>_FILE, not both"}`; a trailing `\r\n` is trimmed exactly like the file form so HMAC keys do not change when moving between forms; `Missing` names `<NAME>`; the `seed()` rule is the same for both forms; the fixture `webserver_ok()` moves to by-value with one variant still on `_FILE`.

Multi-line and formats: the JWT ed25519 key travels as base64 of the PEM, one token without spaces, `$`, `#` or quotes (`openssl genpkey -algorithm ed25519 | base64 | tr -d '\n'`); raw PEM is still accepted (Kubernetes, `_FILE`, a double-quoted value). Do NOT use `\n` escapes: `pem_der` (jwt.rs:167-169) only strips whitespace, so a literal `\` and `n` would break the decode. Helper `pem_dari_nilai` lives in core so OIDC `private_key_jwt` can reuse it; called at server.rs:196-205; `POOLROUTER_JWT_VERIFY_KEY` (public) also value-first (server.rs:48,198). KEK: use 64 hex or base64 in env; the raw 32 byte form is unsafe in env (NUL, `#`, `$`, quotes, the `trim()` at secret.rs:114, non-UTF-8 becomes "Missing" at config.rs:176), so document it as `_FILE` only and leave the parser alone. Values in an env file must not contain `$` because `--env-file` interpolates (Makefile:31); generators use hex or base64.

Third-party containers, never through argv: postgres `POSTGRES_PASSWORD: ${POSTGRES_PASSWORD:?}` (officially supported); redis `REDISCLI_AUTH: ${POOLROUTER_REDIS_PASSWORD:?}` with the builtin `printf` writing `/tmp/redis.conf` from `$$REDISCLI_AUTH` and the healthcheck `redis-cli --no-auth-warning ping`; rabbitmq: drop the custom entrypoint (compose.yaml:86-94) for `RABBITMQ_DEFAULT_PASS: ${POOLROUTER_RABBITMQ_PASSWORD:?}` (the entrypoint already exports that variable, so it is proven); db-bootstrap: `PGPASSWORD` plus the 10 role variables (`PGPASSWORD_FILE` at :122 is not a libpq feature, delete it), `bootstrap.sql:14-23` uses `\getenv` (psql 17) with no shell, and `bootstrap.sh` checks env first then falls back to the `POOLROUTER_SECRETS_DIR` files via `export` inside the shell, so `run.sh`, `uji-pg.sh` and `k20-load.sh` need no change; backup: `pr-pg-entrypoint.sh:14-29` env first and file as fallback, `pr-drill.sh` passes `-e PGBACKREST_REPO1_CIPHER_PASS` without `=value`; TLS certificates and keys stay files.

`env_file:` versus `environment:`: do NOT use `env_file:` as portal-adpem does. That pattern fits a single identity, but here it would send the owner password to every container (violating the lint rule at compose-lint.sh:89-95) and the dev webserver would refuse to start because `POOLROUTER_SEED_PASSWORD` leaks in (config.rs:524-531). Use one env file through `--env-file` as today plus `environment: NAME: ${NAME:?}` per service. For `docker inspect` both ways put the value in `Config.Env`; verify once with `podman inspect` at implementation time.

No leaks: `SecretString` redacts `Debug` and the test `debug_output_never_shows_secrets` is extended to both forms; `Problem` carries only the variable name; `/readyz` and `/metrics` never read env; the `stty` spawned at cli/src/lib.rs:318,348 inherits env, so add `.env_clear()`. Residual risk: anyone with engine access sees values through `inspect` or `/proc/1/environ`; recorded in ADR-0013 (secret by value plus first admin from env; it replaces rule 2 "Kontrak env v1", a document that is not in this repo).

File order: (1) config.rs (+ PEM helper), server.rs, the `..._FILE missing` strings in worker/main.rs:130, controller/main.rs:114, server.rs:197,262,267, listener.rs:115,122, cli/src/lib.rs:43,386,402, cli/src/main.rs:27 and secret.rs:7; (2) bootstrap.sh and bootstrap.sql; (3) compose.yaml (header :7-10, every service, delete :330-364) and compose.dev.yaml (:20-26, :51-54); (4) compose-lint.sh (owner rule becomes env names, plus a new rule that secret keys must be `${...}` not literals; fixture bad-owner-secret.yaml updated, new bad-secret-literal.yaml); (5) env/{dev,staging,prod}.env.example and the root .env.example; (6) Makefile:28-30 (`EXTRA_MOUNTS` without the secrets dir) and the comments at :52-63, plus a `dev-env` target; (7) test/dind.sh:26-27,85,107,161, compose-portability.yml:50-75,105-120,147 and e2e-api-asli.sh:96-113; (8) backup; (9) docs: deploy.md, backup-restore.md, dlq.md:83 (its `-p` has always been argv), skema-f0.md:8, skema-f1.md:10, README.md:21-22,95, DESIGN.md:336 and ADR-0013.

Dev flow: new script `scripts/dev-env.sh` with `gen <out>` (a complete dev.env with random values, `chmod 600`, refuses to overwrite) and `from-dir <secrets_dir> <out>` (converts the old secret directory byte-identically; used for `~/.poolrouter-dev` and the staging/PoC hosts so volumes, the KEK and the HMAC keys stay valid; compare `kek_id` before and after). `mk.sh` does not change. Deleting `~/.poolrouter-dev/secrets` happens after the stack is healthy and only after asking the owner.

Proof: `cargo test` of the config module and the PEM helper; `make compose-lint`; the V3 DinD smoke (postgres, redis, rabbitmq) in CI plus a step that fails when a secret value shows up in the harness output; locally a fresh project through `compose-first-run` until `/readyz` is 200.

## D2: first admin from environment

- Where: the `migrate` job, after `terapkan` (cli/src/bin/migrate.rs:49). It always runs after the schema exists (the webserver can start before migrate, Makefile:52-73, so putting it there would need a retry loop), runs once with no replica, keeps the secret in a short-lived job whose exit code is visible, and audit is written by direct INSERT (audit.rs:591,625) with the owner owning the table and the only `current_user` trigger being for `pr_job_arsip` (config.sql:333). The controller is rejected because it has no grant on `admin_user`.
- It cannot recreate an admin: `pr_admin_api` has no DELETE (grants.sql:116) and the `EXISTS` check counts inactive accounts too.
- Config: `Component::Migrate` reads the pair `_USERNAME` + `_PASSWORD`; only one of them set is refused; `KebijakanPassword::f0()` (minimum 15) is checked at load without echoing the value.
- Logic in migrasi.rs so it is testable in cli_bootstrap_pg.rs: `EXISTS` first (so argon2 does not run on every migrate), then `kelola::bootstrap` (already under an advisory lock); `BootstrapDitolak` gives exit 0 plus WARN "admin accounts exist; remove POOLROUTER_BOOTSTRAP_ADMIN_* from the environment" (the warning is needed because a leftover secret stays visible in `inspect`); a database error gives exit 1; rerun is safe. Audit reason (style of `ALASAN_SEED`): "bootstrap platform_admin pertama dari POOLROUTER_BOOTSTRAP_ADMIN_* oleh job migrate (ADR-0013)".
- Forced password change at first login does not exist, and there is no password change path at all (no `SET password_hash`, `ganti_sandi` is refused at 20_constraints.sql:307). Smallest design: a column `wajib_ganti_password`, an endpoint `POST /auth/me/password`, gating in gerbang.rs while the flag is on, an `audit_login` extension and a UI screen; size M-L and it collides with login.rs, sesi.rs, gerbang.rs. Default: a separate task after MFA (it is also part of docs/superpowers/specs/2026-11-18-user-management-design.md).
- Seed: dev.env leaves the bootstrap variables empty; if filled anyway `seed pengguna` still runs because it does not require an empty table (kelola_pengguna.rs:868-882). The "schema only" comments at Makefile:60-63 and deploy.md:153 are updated.

## Collisions with the MFA agent

High: config.rs, compose.yaml, the env examples; also docs/superpowers/specs/2026-11-17-mfa-optional-and-sso-design.md:71 says `_CLIENT_SECRET_FILE` and refuses by-value, which directly contradicts D1 and must be coordinated now (OIDC joins the secret list value-first with `_FILE` as fallback). Medium: compose-lint.sh; `migrations/` numbering and the run.sh block :194-225; kelola_pengguna.rs, audit.rs, cli/src/lib.rs, cli_pg.rs (already modified, D3 touches other functions but the same working tree); backend/README.md. Low: strings in listener.rs. login.rs, sesi.rs and gerbang.rs are not touched.

## Top risks and defaults

1. KEK, HMAC or role passwords change during conversion, so provider secrets cannot be decrypted and role logins fail. Default: use `from-dir`, never regenerate on an existing volume, compare `kek_id`.
2. Simultaneous edits in the same working tree. Default: D1 waits for the MFA work or runs in a separate git worktree, while D3 goes first.
3. The MFA spec and the external env contract still say "refuse by-value". Default: ADR-0013 supersedes it; OIDC joins the new secret list value-first with `_FILE` as a fallback.
4. More exposure through `inspect` and the engine API. Default: accepted per the owner, with per-service scoping, a lint against literals and a 0600 env file outside the repo.
5. The bootstrap password lives on without a forced change or rotation. Default: a WARN on every migrate, a runbook step to remove the variable and enable self-service MFA, and the password-change task follows.

Side finding: `POOLROUTER_NIK_HMAC_KEY` is required for the webserver (config.rs:87) but is never read in any crate; reported only, not changed. It connects to the earlier finding that the audit rows hash NIK with a plain sha256.
