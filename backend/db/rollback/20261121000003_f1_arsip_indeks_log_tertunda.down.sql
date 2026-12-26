-- no-transaction
-- Rollback 20261121000003_f1_arsip_indeks_log_tertunda.sql. Run outside a transaction (no `psql -1`), before the rollback of 20261121000001.
-- Also drops an INVALID index a failed CONCURRENTLY build left behind.
DROP INDEX CONCURRENTLY IF EXISTS transaction_log_arsip_tertunda_idx;
