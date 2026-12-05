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

- `package.json` pins webpack to 5.108.4 through `pnpm.overrides`. With webpack 5.112.2 the client bundle fails with "Cannot get final name for export '__esModule'" on the CommonJS files of `docusaurus-theme-openapi-docs`. Remove the override once a fixed webpack is in range of Docusaurus.
- Search is local (`@easyops-cn/docusaurus-search-local`). `lunr-languages` has no Indonesian module, so the config uses `language: ['en']` with the stemmer and stop word filter off. Indonesian queries match whole words only, without stemming.
- `url` in `docusaurus.config.ts` is a placeholder; set it before any deploy.
