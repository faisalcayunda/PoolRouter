-- Rollback 20261124000002_webhook_http_dan_rotasi_duluan.sql. Refuses if a row was created by rotate-first
-- (webhook_url still NULL): restoring NOT NULL and the https-only CHECK would fail on it. Resolve those rows
-- (set an address via putWebhookConfig or delete them) before rolling back.
SET LOCAL lock_timeout = '3s';

DO $$
BEGIN
  IF EXISTS (SELECT 1 FROM client_webhook WHERE webhook_url IS NULL) THEN
    RAISE EXCEPTION 'rollback ditolak: ada baris client_webhook tanpa webhook_url (dari rotasi-duluan)';
  END IF;
END $$;

ALTER TABLE client_webhook ALTER COLUMN aktif DROP DEFAULT;
ALTER TABLE client_webhook DROP CONSTRAINT IF EXISTS ck_webhook_url_skema;
ALTER TABLE client_webhook ALTER COLUMN webhook_url SET NOT NULL;
ALTER TABLE client_webhook ADD CONSTRAINT client_webhook_webhook_url_check CHECK (webhook_url ~ '^https://');
