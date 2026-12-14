# PoolRouter

A quota-aware API gateway in Rust that sits between many consuming applications and a rate-limited
population-data provider. One door in, one shared quota out: every call is authenticated, queued,
accounted for, and auditable.

> Built for a regulated civil-registry integration (Indonesian population documents). All demo data
> is synthetic: 16-digit NIK placeholders prefixed with `00`.

## Why this exists

A single data provider allows roughly 1,000,000 lookups per day with a hard per-day and per-client
cap. Consuming apps still need synchronous answers, asynchronous bulk jobs, retries, and a
defensible audit trail. PoolRouter turns that constraint into a product:

- **Compliance over throughput.** Rate and quota checks happen at intake, on a rolling 24-hour
  window, so a burst cannot push the provider over its cap.
- **Failure is normal.** Requests survive worker crashes, lost broker messages, and upstream
  timeouts; a reconciler closes what cannot be recovered.
- **Sensitive data stays put.** The broker only ever sees a `request_id`. NIK values live in
  PostgreSQL, masked in the UI, and are never written to logs.

## What it does

| Capability | Detail |
|---|---|
| Sync and async intake | `POST /v1/endpoints/{id}/sync` answers inline; `enqueueAsync` returns a `request_id` and a webhook later |
| Distributed quota | Rolling 24-hour counters, sync/async split, per-pool concurrency slots, Redis-based and fail-closed |
| Fair dispatch | Strict priority with aging, random order inside a level, jittered retries with a retry budget |
| Durable state machine | PostgreSQL is the only source of truth; conditional transitions settle every race |
| Idempotency | `Idempotency-Key` with per-client HMAC keys, conflict detection |
| Webhooks | Signed delivery (Standard Webhooks format), retry and dead-letter handling |
| Admin console | React + Material Design 3 SPA: providers, endpoints, pools, clients, credentials, quota, logs |
| Auditor workflow | Masked NIK by default; full view requires a written reason; CSV export with SHA-256 checksum; every read is audited |
| Contract-first API | OpenAPI 3.1 for both APIs, generated docs, RFC 9457 error catalogue, schema conformance gate |
| Ops | Docker/Podman Compose for dev and PoC, per-role database accounts, healthchecks, backups and restore drills |

## Architecture

```mermaid
flowchart LR
  subgraph Clients
    C[Consumer apps]
  end
  UI[Admin and auditor console]

  subgraph PoolRouter
    W[webserver<br/>axum]
    D[controller<br/>dispatcher + reconciler]
    K[worker<br/>queue consumer]
  end

  PG[(PostgreSQL 17<br/>source of truth)]
  R[(Redis<br/>rate limit + quota)]
  MQ[[RabbitMQ<br/>request_id only]]
  U[Upstream provider]

  C -- REST sync/async --> W
  UI -- Admin API --> W
  W --> PG
  W --> R
  W -- sync path --> U
  D --> PG
  D --> R
  D -- publish request_id --> MQ
  MQ -- consume --> K
  K --> PG
  K --> R
  K -- HTTP --> U
  D -- signed webhook --> C
```

The three services are separate binaries that share a domain crate. They never call each other
directly: coordination happens through PostgreSQL, Redis, and the queue.

## Stack

- **Backend:** Rust 2024, axum 0.8, tokio, sqlx (PostgreSQL), Redis, apalis + lapin (RabbitMQ)
- **Data:** PostgreSQL 17, Redis 7, RabbitMQ 4
- **Frontend:** React 19, Vite, TypeScript, React Aria Components, Tailwind, i18next, Vitest + Playwright
- **Docs:** Docusaurus 3 with `docusaurus-plugin-openapi-docs`, generated from the OpenAPI files
- **Delivery:** multi-stage Containerfile, Docker Compose v2 for dev/staging/PoC, GitHub Actions gates

## Repository layout

```
backend/       Rust workspace: core, adapter-provider, webserver, controller, worker, queue, cli
backend/openapi/   OpenAPI 3.1 contracts for the downstream and admin APIs
backend/migrations/  schema, functions, role grants (with rollback scripts)
frontend/      admin and auditor SPA
deploy/        Compose stacks, env templates, lint and harness scripts
docs/          ADRs, threat model, runbooks, schema notes, error catalogue
docs-site/     Docusaurus site for API consumers
perf/          load-test plan and synthetic data generator
scripts/       build lock, image and contract helpers
```

## Run it locally

Requirements: Podman 5+ or Docker Engine 27+ with Compose v2. No Rust or Node toolchain on the
host: all builds run in pinned containers.

```sh
cp deploy/compose/env/dev.env.example deploy/compose/env/dev.env
# fill the secret paths; secrets themselves live outside the repo

make compose-config  ENV=dev
make compose-up      ENV=dev CONTAINER_ENGINE=podman
make compose-migrate ENV=dev
make compose-seed    ENV=dev            # synthetic users, providers, pools, clients
```

Then check health and logs:

```sh
make compose-ps   ENV=dev
make compose-logs ENV=dev
```

The full deployment path, secret layout, staging lane, and rollback procedure are in
[`docs/runbook/deploy.md`](docs/runbook/deploy.md).

## Quality gates

```sh
make setup test lint RUNNER=podman FRONTEND_RUNNER=podman CONTAINER_LABEL=arctiva.issue=LOCAL-1
```

- **Rust:** unit and integration tests, clippy, `cargo deny`, forbidden `unsafe`
- **Database:** migrations from empty, grant matrix per role, constraint and function tests, F1
  rollback round-trip
- **Frontend:** Vitest, ESLint, Playwright e2e, generated-API clients checked into the repo
- **Contracts:** OpenAPI diff (`oasdiff`), generated spec matches the handlers
- **Security:** gitleaks, Semgrep, SBOM, container image scan

## Security model

- Secrets only through `<NAME>_FILE` paths, never argv or env values, never committed
- One database role per component; grants tested, not assumed
- NIK hashed with HMAC for search, encrypted payloads with a KEK, append-only audit tables
- Admin sessions with TOTP MFA, origin checks, and revocation on role change
- Threat model and residual risks: [`docs/threat-model/tm-0001-f0.md`](docs/threat-model/tm-0001-f0.md)

## Documentation

- [Architecture decision](docs/adr/0001-arsitektur-poolrouter.md)
- [Provider adapter contract](docs/adr/0002-adapter-provider-dukcapil.md)
- [Web UI stack and component catalogue](docs/adr/0003-stack-web-ui.md)
- [Rust crate layout](docs/adr/0004-stack-crate-rust.md)
- [Schema notes](docs/db/skema-f0.md)
- [Error catalogue](docs/masalah.md)
- [API docs site](docs-site/README.md)

Design documents are written in Indonesian; code, API contracts, and the README are in English.

## Status

F0 is implemented: downstream and admin APIs, quota, dispatch, worker, webhooks, audit, and the
admin console. The stack runs as a Compose deployment for a proof-of-concept environment.
F1 work (Kubernetes production manifests, object-storage archive, circuit breaker, further admin
screens) is designed in the ADRs but not yet shipped.

## License

Not licensed for reuse. The API contracts carry `UNLICENSED`; all rights reserved.
