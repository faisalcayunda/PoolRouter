# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Two audiences of equal weight (confirmed by the owner):

- **Internal BGN operators of the admin UI.** Four roles from the contract: `platform_admin`, `operator`, `auditor`, `client_owner`. They configure providers, pools and endpoints, manage clients and credentials, watch quota, and search logs and audit trails. Auditors may see NIK; other roles may not.
- **Developers of BGN applications that call the downstream API** (the contract names MPM, LKS and SIPHR). They read the docs site to get a token, send sync or async requests, handle errors and verify webhooks.

## Product Purpose

PoolRouter is a quota-based API gateway (`README.md`). BGN applications send verification requests through one entry point, synchronously or asynchronously. The gateway enforces the provider's quota, keeps NIK and credentials safe, and must not lose a request (ADR-0001). The first provider is Dukcapil "Verify By Element".

Success: a consuming application integrates from the docs alone, and operators can see and control quota, state and failures without reading code or logs.

## Positioning

Confirmed by the owner: a quota gateway for Dukcapil, the single door that guards quota and NIK when BGN applications verify data against Dukcapil. It should look like a serious internal government tool, neutral and restrained.

## Operating Context

- On-prem. Local and dev run on Podman through Compose; the runbook places production F1 on Kubernetes.
- No production environment exists yet (owner, 2026-11-16), so contracts may still change freely.
- The repo is on GitLab (`sipgn-git.example.com`). The PoC phase waits on facts from Dukcapil that are still open (certificate, latency, error codes; ADR-0002 P-3).
- Docs and UI copy: Indonesian prose with English technical terms (owner's rule, 2026-11-16).

## Capabilities and Constraints

- Downstream API: `/v1`, six operations plus a `requestTerminal` webhook. Mode (sync or async) is chosen by the path. Auth is OAuth2 client credentials (900 second token, no refresh token) or an `X-API-Key` header.
- Admin API: `/admin/v1`, cookie session, optional TOTP MFA that each user turns on from the account settings page (never mandatory, ADR-0011), role-based access, every write audited.
- Errors are `application/problem+json` on both APIs: `status`, `title`, `code` (a closed list of English snake_case identifiers), `detail` (one English sentence) and extension members; no `type` member and no `kode` (amended 2026-11-20, no legacy names). Validation errors list items of `loc`, `type`, `msg` and optional `ctx`, never the submitted value.
- The OpenAPI contracts are generated from the Rust code and checked by `make openapi-check`; the docs site reads them in place.
- NIK, secrets and credentials never appear in the repo, logs, docs or responses outside the roles allowed to see them.
- The admin UI follows the Material 3 contract in ADR-0003 and ADR-0008. The docs site is built with Docusaurus.
- Undecided: the host and domain of the docs site, a sandbox URL for the API Explorer, and the container registry replacing `ghcr.io/<owner>/*`.

## Brand Commitments

- The name is PoolRouter.
- The docs site must look and work like docs.strapi.io (owner request); reproduce its layout and patterns, never its brand assets.

## Evidence on Hand

- No real customers, testimonials, benchmarks or usage figures exist. Do not invent any.
- Only synthetic data: seed users, "Client Sintetis Seed", and a mock Dukcapil service.
- The real Dukcapil certificate and latency are unknown (ADR-0001 and ADR-0002).
- The contract examples in `backend/openapi/*.yaml` are the only approved sample payloads.

## Product Principles

1. NIK and secrets are never shown to a role that may not see them, in any surface.
2. Say exactly what the system does. Docs are derived from the contract, never from intentions.
3. Failures are explicit: a rejected, expired or lost request is visible with its `code`, never silent.
4. Operators scan fast and act carefully: destructive actions say what they will do before they do it.

## Accessibility & Inclusion

WCAG 2.2 AA (owner-confirmed). The UI already runs axe tests.
