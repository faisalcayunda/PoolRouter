-- no-transaction
-- Rollback 20261126000010_f2_rute_indeks.sql (ADR-0014). Run outside a transaction (no `psql -1`), before the rollback of
-- 20261126000001. It also removes an INVALID index left by a CREATE INDEX CONCURRENTLY that failed.
DROP INDEX CONCURRENTLY IF EXISTS request_antre_upool_idx;
