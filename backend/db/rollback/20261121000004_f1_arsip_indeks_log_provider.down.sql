-- no-transaction
-- Rollback 20261121000004_f1_arsip_indeks_log_provider.sql. Run outside a transaction (no `psql -1`), before the rollback of 20261121000001.
-- Also drops an INVALID index a failed CONCURRENTLY build left behind.
DROP INDEX CONCURRENTLY IF EXISTS transaction_log_provider_requested_idx;
