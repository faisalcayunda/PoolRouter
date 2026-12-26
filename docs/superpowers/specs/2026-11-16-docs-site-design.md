# Downstream API documentation site

Status: approved by the owner in conversation, 2026-11-16. Not committed.

## Intent

Consumers of the PoolRouter downstream API (ORG applications such as MPM, LKS and SIPHR) get a documentation site styled after docs.strapi.io: left sidebar, centre content, right table of contents, local search, dark mode. The reference pages come from the existing OpenAPI contract so they cannot drift from the code.

## Goals

- Reference pages for the six downstream operations and the `requestTerminal` webhook, generated from `backend/openapi/downstream-api.yaml` with no copy of the spec.
- Hand-written guides in Indonesian: introduction, quick start, authentication (OAuth client credentials with a 15 minute token, or `X-API-Key`), sync versus async, webhooks with signature verification, idempotency and rate limits.
- An error code page for the 16 `ProblemKodeDown` codes, generated from `docs/masalah.md`.
- Content comes only from the spec, `backend/openapi/DESIGN.md` and `docs/masalah.md`.

## Non-goals and anti-goals

- No admin API, no `backend-cli` pages.
- No deploy, no CI wiring. Both need a separate explicit yes.
- No Algolia or other hosted search (on-prem constraint).
- Anti-goal: hand-copied endpoint tables that can disagree with the YAML.

## Constraints

- Language: Indonesian, matching the spec, `masalah.md` and the ADRs.
- The spec has no `servers:` block. Examples use the placeholder `https://<host-poolrouter>` and the API Explorer "try it" panel is disabled until a sandbox URL exists.
- `masalah.md` also holds admin-only codes. The error page filters to the 16 downstream codes and the build fails if the set differs from `ProblemKodeDown`.
- Node v26.11.1 and pnpm 10.34.9 are installed locally. The frontend already uses pnpm.

## Approaches

- A. Docusaurus with `docusaurus-plugin-openapi-docs` (chosen). Strapi's own site is Docusaurus (checked against the live HTML), so layout, search, TOC and dark mode come for free. Cost: a second Node toolchain in `docs-site/`.
- B. Custom React + Vite + Tailwind. Same stack as `frontend/`, but sidebar, search, MDX and OpenAPI rendering would all be built by hand.
- C. Scalar or Redoc. Fastest, but not the Strapi look and awkward for non-endpoint guides.

## Design

- New folder `docs-site/` at the repo root. Generated MDX goes in `.gitignore`.
- Plugin config: `specPath` pointing at `../backend/openapi/downstream-api.yaml`, `groupPathsBy: tag`.
- Local search plugin, Strapi-like accent color, `onBrokenLinks: throw`.
- Hand-written guides live in `docs-site/docs/` as MDX.

## Known risk, resolved first

The plugin documentation mentions `x-webhooks` and a webhook event method, but does not confirm it reads the native OpenAPI 3.1 `webhooks:` block (line 765 of the spec). The first implementation step is a spike generating from the real YAML. If the webhook does not render, that single page is written by hand in MDX.

## Done means

- `pnpm build` passes with broken links set to throw.
- Six operations and the webhook are visible in the dev server.
- The error page lists exactly the 16 `ProblemKodeDown` codes.

## Left to the builder

Sidebar ordering, exact accent color values, MDX component choices, the script that extracts codes from `masalah.md`.
