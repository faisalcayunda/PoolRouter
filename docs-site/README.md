# PoolRouter downstream API docs site

Spike result (2026-11-16): `docusaurus-plugin-openapi-docs` 5.2.0 generates the
`requestTerminal` page (`docs/api/request-terminal.api.mdx`) from the native
OpenAPI 3.1 `webhooks:` block, so no hand-written webhook reference page is needed.

## Commands

- `pnpm gen`: generate API pages from `../backend/openapi/downstream-api.yaml` and the error code page from `../docs/masalah.md`.
- `pnpm start` / `pnpm build`: run `gen` first, then Docusaurus.
- `pnpm serve`: serve the built site.
- `pnpm test`: unit tests for the error code page generator.

Generated files (`docs/api/`, `docs/kode-error.md`) are gitignored.

## Notes

- `package.json` has a `browserslist` field. Without it, Docusaurus 3.10 builds the client with Babel's old default targets, which inject `@babel/runtime/helpers/esm/*` imports into the CommonJS files of `docusaurus-theme-openapi-docs`. Webpack then treats those files as ES modules, leaves `exports.x = ...` as is, and the browser throws "ReferenceError: exports is not defined" (`ApiExplorer/Authorization/slice.js`). The same cause made webpack 5.112 fail the build with "Cannot get final name for export '__esModule'", so no webpack pin is needed. Do not remove `browserslist` or add `"type": "module"` to `package.json`.
- In `pnpm start` the browser console shows a React warning "Each child in a list should have a unique key prop" from `ResponseHeaders` in `docusaurus-theme-openapi-docs` 5.2.0 (`lib/theme/ResponseHeaders/index.js`, no `key` on the mapped items). It is a development-only warning in the theme and does not appear in the production build.
- Search is local (`@easyops-cn/docusaurus-search-local`). `lunr-languages` has no Indonesian module, so the config uses `language: ['en']` with the stemmer and stop word filter off. Indonesian queries match whole words only, without stemming.
- `url` and `baseUrl` come from `DOCS_SITE_URL` (default `http://localhost:3000`) and `DOCS_BASE_URL` (default `/`; must start and end with `/`). The container image builds with `DOCS_BASE_URL=/docs/`; see `docs/runbook/deploy.md`, section "Docs site".
