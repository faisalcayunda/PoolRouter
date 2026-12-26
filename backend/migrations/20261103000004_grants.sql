-- F0 schema, part 4: grants per component role (SHAA-193).
-- Source: ADR-0001 rev 15 section 7.2, data contract v0.7.10 sections 8.1, 8.1a, 8.1b.
-- Roles (pr_api, pr_admin_api, pr_controller, pr_worker, pr_webhook) come from backend/db/bootstrap.sh.
-- Column grants only on request / transaction_log / client / client_kredensial / client_webhook.
-- An UPDATE that reads a column in WHERE or RETURNING needs SELECT on it, so CAS columns stay readable.

-- Client cancel (K-19) and the sync outcome; payload purge goes through fn_purge_p02.
-- 8.1: the webserver service account may WRITE the NIK and the input payload, not read them. A-01: full NIK and
-- payload are readable only through audited SECURITY DEFINER functions, pr_worker and pr_webhook. So no `nik`,
-- `request_payload` or `response_payload` here, and no table-level SELECT (which would grant every column).
-- Sync path: write NIK / request payload once, then the outcome. Trigger R-03 limits the update.

-- 8.1b: status columns only, no credential hash columns


-- W-02: exactly eight columns of client_webhook, plus the allowlist

-- Entity status flags (aktif) change only through fn_nonaktifkan_entitas / fn_aktifkan_entitas (audit + mass cancel).
-- Credentials: hash is write-only; status / dicabut_* only through fn_set_status_kredensial (EN-03).
-- fn_set_status_kredensial is NOT granted to pr_admin_api: the only sanctioned path is
-- fn_nonaktifkan_entitas('kredensial', ...), which checks client ownership, writes audit_konfigurasi and cancels
-- waiting requests (EN-03, EN-08, DQ-37 e-f). A direct call would skip all three, so the grant is revoked.
-- Webhook config: secret columns write-only (W-03)
-- Provider secrets: write-only
-- audit_akses: INSERT only; reading goes through fn_lihat_audit (E-06)
-- audit_login (ADR-0003 3.6): written through fn_catat_login (SECURITY DEFINER) so the id is a UUIDv7; the table
-- itself is not writable by the role and not readable by anyone.
-- Explicit: no direct credential-revocation path. Reached only from fn_nonaktifkan_entitas (SECURITY DEFINER).
REVOKE ALL ON FUNCTION fn_set_status_kredensial(uuid, text, uuid, text) FROM PUBLIC;

-- ================================================================ defaults for later migrations
-- Every function above revokes EXECUTE from PUBLIC by hand. Make that the default instead of a habit: a function
-- added by a later migration (created by poolrouter_owner) must not be executable by PUBLIC either. Grants stay
-- explicit and per role, as for the functions above.
ALTER DEFAULT PRIVILEGES IN SCHEMA public REVOKE EXECUTE ON FUNCTIONS FROM PUBLIC;

-- ---------------------------------------------------------------- webhook claim (ARC-73, AC-26)
-- `pr_webhook` owns the five webhook_* columns of `request`, but a plain column UPDATE still fails: the
-- BEFORE UPDATE triggers (request_transisi, request_history_wajib, ...) read columns the role is deliberately
-- not granted (W-02). The claim therefore goes through one SECURITY DEFINER function that touches only those
-- five columns; EXECUTE is granted to pr_webhook alone right here.
CREATE FUNCTION fn_klaim_webhook(
  p_request_id uuid,
  p_sekarang timestamptz,
  p_http_status integer,
  p_galat text)
RETURNS integer
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
DECLARE
  n integer;
BEGIN
  UPDATE public.request
     SET webhook_attempt_count = 1,
         webhook_last_at = p_sekarang,
         webhook_status = CASE WHEN p_galat IS NULL THEN webhook_status ELSE 'gagal' END,
         webhook_last_http_status = p_http_status,
         webhook_last_error = p_galat
   WHERE request_id = p_request_id
     AND webhook_status = 'menunggu'
     AND webhook_attempt_count = 0
     AND (p_galat IS NULL OR webhook_last_at < p_sekarang - interval '5 minutes');
  GET DIAGNOSTICS n = ROW_COUNT;
  RETURN n;
END $$;
REVOKE ALL ON FUNCTION fn_klaim_webhook(uuid, timestamptz, integer, text) FROM PUBLIC;

-- AC-26: a claim older than the given limit is closed `gagal` without a second send. The age test lives
-- inside the function: the outbox scan only runs on columns pr_webhook may read, and comparing
-- webhook_last_at to a bound timestamp in the scan fails with "permission denied for table request"
-- (most likely a plan-time permission check on the column's index) even though the column is granted.
CREATE FUNCTION fn_tutup_klaim_macet(p_sekarang timestamptz, p_detik integer)
RETURNS bigint
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = pg_catalog, public
AS $$
DECLARE
  n bigint;
BEGIN
  UPDATE public.request
     SET webhook_status = 'gagal',
         webhook_last_error = 'klaim_kedaluwarsa'
   WHERE webhook_status = 'menunggu'
     AND webhook_attempt_count = 1
     AND webhook_last_at < p_sekarang - make_interval(secs => p_detik);
  GET DIAGNOSTICS n = ROW_COUNT;
  RETURN n;
END $$;
REVOKE ALL ON FUNCTION fn_tutup_klaim_macet(timestamptz, integer) FROM PUBLIC;

