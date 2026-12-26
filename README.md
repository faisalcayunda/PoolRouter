# PoolRouter

PoolRouter is a quota-based API gateway (gateway API berkuota). BGN applications send verification requests to Dukcapil through one entry point, and the gateway enforces the provider quota and keeps NIK and credentials safe. See `PRODUCT.md` for purpose and users.

## Status

No production environment exists yet (owner, 2026-11-16), so contracts may still change. The repo currently contains:

- `backend/`: Rust workspace with `webserver`, `controller`, `worker`, `backend-cli`, and supporting crates (`backend/crates/`), plus the OpenAPI contracts (`backend/openapi/downstream-api.yaml`, `admin-api.yaml`), SQL migrations and database tests. See `backend/README.md`.
- `frontend/`: the admin UI, a React + TypeScript SPA (Vite, React Aria Components). See `frontend/README.md` and `DESIGN.md`.
- `docs-site/`: the Docusaurus docs site for developers of the downstream API, built as its own image (`make image-docs`) and served under `/docs/`. See `docs-site/README.md` and `docs/runbook/deploy.md`, section "Docs site".
- `deploy/compose/`: Compose files for dev, staging and the PoC environment, plus monitoring, backup and lint helpers.
- `perf/` and `scripts/`: load test material (k6, a mock Dukcapil service) and helper scripts.
- `docs/`: decision records in `docs/adr/`, runbooks in `docs/runbook/` (start with `deploy.md`; monitoring of multi-account routes and the `PoolRouterSemuaAkunTerbuka` alert are in `pemantauan.md`), the threat model in `docs/threat-model/`, data schema notes in `docs/db/`, load test plans in `docs/perf/`, and the error code list in `docs/masalah.md`.

To run the whole stack locally, `example.env` at the repo root is the complete, commented env template (placeholders only, never real secrets): create the real file outside the repo with `sh scripts/dev-env.sh gen <path outside repo>/dev.env`, then follow `docs/runbook/deploy.md`. A step-by-step local development guide (in Indonesian: env file, images, compose up, seed, login, optional profiles, tests, DB reset, troubleshooting) is in `docs/runbook/panduan-dev-lokal.md`.

Gates run in containers through the root `Makefile` (`make help` lists the targets).
