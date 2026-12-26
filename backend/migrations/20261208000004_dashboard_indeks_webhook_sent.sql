-- no-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS webhook_log_sent_idx
  ON webhook_log (sent_at DESC);
