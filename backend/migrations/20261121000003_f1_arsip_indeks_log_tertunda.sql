-- no-transaction
-- F1 archive (BE-4): partial index for the units still to archive, N6 of the data-loss review.
--
-- The controller (arsip_jadwal) and the worker (JobArsip::jalankan_provider) look for completed rows that never got
-- archived_at, per provider and older than the online window. The index holds only those rows, so it follows the backlog,
-- not the whole log, and shrinks as the job catches up. See 20261121000002 for why the file is `-- no-transaction` and
-- has exactly one statement.
-- Rollback: backend/db/rollback/20261121000003_f1_arsip_indeks_log_tertunda.down.sql.
CREATE INDEX CONCURRENTLY transaction_log_arsip_tertunda_idx ON transaction_log (provider_id, requested_at)
  WHERE archived_at IS NULL AND status_akses IS NOT NULL;
