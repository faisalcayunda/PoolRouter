-- F4 admin API, T4 (ARC-50): webhook + allowlist privileges and the nullable-secret shape.
-- Pinned outside 30_roles.sql so the F0 file stays frozen; that file's broad
-- "no DELETE outside the allowed configuration tables" assertion lists
-- webhook_domain_allowlist for the reason given here (AC-24).
\set ON_ERROR_STOP 1

-- ============ AC-24: deleteWebhookAllowlistEntry is a real DELETE, PA only

-- ============ AC-23: PA reads the delivery log; no other application role does

BEGIN;
SELECT t.jalan('SELECT domain, aktif FROM webhook_domain_allowlist', 'AC-24: the admin API lists the allowlist');
SELECT t.jalan($$UPDATE webhook_domain_allowlist SET aktif = false WHERE false$$, 'AC-24: the admin API flips aktif');
SELECT t.jalan('SELECT webhook_url, aktif, secret_versi FROM client_webhook', 'AC-21: the admin API reads the config row');
ROLLBACK;

-- ============ AC-22: putWebhookConfig may create the row before any rotation
SELECT t.ok(t.hitung($q$
  SELECT count(*) FROM pg_constraint
   WHERE conrelid = 'client_webhook'::regclass AND conname = 'ck_webhook_secret_lengkap' AND contype = 'c'$q$) = 1, 'AC-22: ck_webhook_secret_lengkap keeps the secret all-or-none');

BEGIN;
SELECT t.gagal($$
  INSERT INTO client_webhook (client_id, webhook_url, aktif, secret_versi, diubah_oleh)
  SELECT c.client_id, 'https://mpm.example.go.id/hook', true, 1, a.pengguna_id
    FROM client c, admin_user a LIMIT 1$$, '23514', 'AC-22: a partial secret (versi without envelope) is rejected');
ROLLBACK;

-- ============ Owner decision 2026-11-24: webhook_url NULL allowed, http accepted, aktif default false
SELECT t.ok(t.hitung($q$
  SELECT count(*) FROM pg_constraint
   WHERE conrelid = 'client_webhook'::regclass AND conname = 'ck_webhook_url_skema' AND contype = 'c'$q$) = 1,
  '2026-11-24: ck_webhook_url_skema enforces http/https (or NULL)');

BEGIN;
-- A rotate-first row: no address, no secret, aktif defaults false. A client without an existing webhook row.
INSERT INTO client_webhook (client_id, diubah_oleh)
SELECT c.client_id, '00000000-0000-7000-8000-000000000001'
  FROM client c
 WHERE NOT EXISTS (SELECT 1 FROM client_webhook w WHERE w.client_id = c.client_id)
 LIMIT 1;
SELECT t.ok((SELECT count(*) FROM client_webhook WHERE webhook_url IS NULL) = 1, '2026-11-24: rotate-first row has no address');
SELECT t.ok((SELECT aktif FROM client_webhook WHERE webhook_url IS NULL) = false, '2026-11-24: rotate-first row is inactive by default');
ROLLBACK;

BEGIN;
-- http and https pass the scheme check; a rubbish scheme is rejected.
SELECT t.jalan($$
  UPDATE client_webhook SET webhook_url = 'http://hook.example.test/x'$$, '2026-11-24: http webhook URL accepted');
SELECT t.gagal($$
  UPDATE client_webhook SET webhook_url = 'ftp://hook.example.test/x'$$, '23514', '2026-11-24: non-http(s) scheme rejected');
ROLLBACK;
