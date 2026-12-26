-- no-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS transaction_log_gagal_requested_idx
  ON transaction_log (requested_at DESC) WHERE status_akses <> 'berhasil';
