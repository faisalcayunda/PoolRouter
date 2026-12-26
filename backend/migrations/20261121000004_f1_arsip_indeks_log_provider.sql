-- no-transaction
-- F1 archive (BE-4): (provider_id, requested_at) on transaction_log, N6 of the data-loss review.
--
-- Reading one provider-day (the object the job writes, the count the delete checks, the rows of one WIB day) is a range
-- on requested_at within one provider. Until now only (requested_at, kode_transaksi), (upstream_pool_id, ...) and
-- (client_id, ...) existed, so each unit was a scan of the day across all providers. See 20261121000002 for why the file
-- is `-- no-transaction` and has exactly one statement.
-- Rollback: backend/db/rollback/20261121000004_f1_arsip_indeks_log_provider.down.sql.
CREATE INDEX CONCURRENTLY transaction_log_provider_requested_idx ON transaction_log (provider_id, requested_at);
