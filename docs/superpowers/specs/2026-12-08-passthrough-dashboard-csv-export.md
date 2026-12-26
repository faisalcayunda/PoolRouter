# Passthrough Provider Responses, 9router-Style Traffic Dashboard, and Operational CSV Log Export

**Date:** 2026-12-08
**Status:** Approved for implementation (grilling completed)

## 1. Phase 1 — Provider Response As-Is (Sync & Async)

- **Scope:** Remove the Dukcapil-specific `status_skor` parser (`poolrouter_core::respons::status_skor` and `adapter_provider::respons`). All providers run in passthrough mode; existing `provider_config_versi.dokumen` rows containing `respons_skema` remain readable (ignored at runtime).
- **Downstream Request Contract:** `POST /v1/endpoints/{endpoint_id}/sync` and `/async` request shapes, auth, intake validation, quota, rate limit, and `Idempotency-Key` remain unchanged.
- **Sync Path (`POST /v1/endpoints/{endpoint_id}/sync`):**
  - When the provider returns an HTTP response (2xx, 4xx, or 5xx, including the last attempt after multi-account failover), PoolRouter forwards the provider's **HTTP status code**, sanitized **`Content-Type`**, and **raw body** (bounded by `BATAS_BODY_RESPONS = 1 MiB`, `{{secret.*}}` scrubbed, other upstream headers stripped, `Cache-Control: no-store`).
  - Response headers added: `X-PoolRouter-Request-Id: <uuid>` and `X-PoolRouter-Source: provider | gateway`.
  - RFC 9457 `application/problem+json` (`X-PoolRouter-Source: gateway`) is emitted only for PoolRouter gate refusals (400/401/403/404/422/429/503) and transport failures without an HTTP response (timeout -> 504 `sync_timeout`, connection/TLS/oversized body -> 502).
- **Async Path (`GET /v1/requests/{queue_id}` & Webhook `requestTerminal`):**
  - `POST .../async` continues to return `202` `{"queue_id", "status": "queued"}`.
  - `RequestStatus` replaces `result` with an optional atomic object `provider_response: { http_status, content_type?, body }`, populated for both `done` and `failed` whenever the final attempt received an HTTP response from the provider (absent on transport failures or after P-03 purge). `body` is parsed JSON when valid JSON or UTF-8 string otherwise, with `{{secret.*}}` scrubbed.
  - Database constraint `chk_output` on `request` is relaxed so `failed` rows may hold `output_payload` (still purged by `fn_purge_p03`).
- **Classification:** Purely transport + HTTP status (`2xx` -> `berhasil`, `401/403` -> `auth_ditolak`, `429` -> `rate_limit_provider`, `5xx` -> `provider_sementara`, other `4xx` -> `lainnya`, transport -> `timeout`/`koneksi`/`tls`).

## 2. Phase 2 — 9router-Style Traffic Issue Dashboard

- **Data Source:** PostgreSQL (`v_transaction_log_tersamar`, `v_request_tersamar`, `webhook_log`, `data_balikan_batch`, `client`, `upstream_pool`, `downstream_endpoint`) + Redis live account health (`pr:sehat:{pool}`). No longer fails 503 when Prometheus is unset or unreachable; Redis unavailability degrades only live account health columns to `null`.
- **RBAC:** `platform_admin` and `operator`. Drill-down links to `/log/<kode_transaksi>` in Recent Issues are rendered only for roles permitted on `/log` (`operator`).
- **UI & API:** Time windows `15m`, `1h`, `6h`, `24h`, `7d` (default `1h`), optional `client_id`, `upstream_pool_id`, `endpoint_id` filters, auto-refresh (`Off` / `15s` / `30s`), and 5 blocks:
  1. KPI Strip (total traffic, success rate %, upstream errors, gate rejections, p50/p95 latency, active queue + DLQ).
  2. Time-Series Charts (pure React SVG, zero inline `style` attributes for strict CSP `style-src 'self'` and WCAG 2.2 AA).
  3. Upstream Account Health & Traffic (circuit breaker state + cooldown, attempts, success rate %, p95, `2xx`/`4xx`/`5xx`/no-HTTP counts, queue & oldest age, last error).
  4. Issue Breakdown (per Client, per HTTP Status/`error_class`, per `reject_reason`).
  5. Recent Issues Feed (latest 30 upstream failures & gate rejections, masked/no NIK, no payloads), plus existing Webhook, Data Balikan, and Quota link.

## 3. Phase 3 — Operational CSV Export & Diagnostic Filters on `/log`

- **Endpoint:** `POST /admin/v1/log/ekspor` (`operator` & `auditor`), using the same filter model as `searchLog` (`dari`, `sampai`, `kode_transaksi`, `queue_id`, `client_id`, `status_akses`, `upstream_pool_id`, `error_class`, `provider_http_status`), screened for NIK fragments (`403 nik_search_forbidden`).
- **Limits & Streaming:** Max 31-day range and 100,000 rows (`422 export_too_large` if exceeded). Streams UTF-8 CSV directly from Rust over `v_transaction_log_tersamar` (online 90-day window), ordered `requested_at ASC`, WIB `+07:00` timestamps, formula-injection-protected cells, `Cache-Control: no-store`.
- **Columns (18):** `requested_at, responded_at, duration_ms, kode_transaksi, queue_id, attempt_no, mode, client_id, client_nama, endpoint_id, upstream_pool_id, upstream_pool_nama, nik_tersamar, status_akses, provider_http_status, provider_response_code, error_class, referensi_client`.
- **Audit:** Writes 1 `audit_akses` row with `aksi = 'ekspor_log'`, `tampilan_nik = 'tersamar'`, `filter_kueri`, and `jumlah_record` (no reason dialog required).
- **Auditor NIK Export:** `POST /admin/v1/auditor/log/ekspor` (`fn_ekspor_log_auditor`) remains unchanged.
