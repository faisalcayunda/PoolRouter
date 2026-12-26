-- no-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS request_rejected_received_idx
  ON request (received_at DESC) WHERE status = 'rejected';
