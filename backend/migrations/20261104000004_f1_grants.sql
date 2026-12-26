-- F1 schema, part 4: grants for the new objects and the three new job roles (SHAA-333).
-- Source: data contract v0.9.5-final F1-5.4, F1-6.5, F1-7.4 MF-09, F1-9 summary table, WR-07.
-- Roles pr_job_balikan, pr_job_arsip and pr_restore come from backend/db/bootstrap.sql (cluster-wide, not a migration;
-- it also gives them CONNECT and USAGE on schema public, so re-run the bootstrap before this migration).
-- F0 column grants were generated from the F0 column list, so new columns on request / transaction_log need explicit grants.
-- Nobody gets DELETE on a new table. Operator (a person role) has no database role at all (AR-08).

-- ================================================================ existing roles, new columns
-- webhook_not_before is deliberately absent here: WR-07 / WR-08 (only pr_webhook reads it, never the client owner).
-- D1: the controller climbs priority and writes the aging history row (history INSERT is already granted).
-- D3 / WR-07: only pr_webhook reads and writes webhook_not_before.
-- Admin API changes the per-pool aging threshold (audited by the API).

-- D6: job arsip is a separate role now (contract 8.1 row replaced); the controller no longer sets archived_at.

-- ================================================================ D7 / MF-09: only the admin API (the CLI runs through it, ADR-0003 3.6c)

-- Reads what composing a batch needs, including the NIK (items carry it); no payload outputs, no secrets, no
-- audit_akses, no client_webhook, no DELETE. Provider secrets are resolved by the worker connection, not here.

-- Reads the partitions it archives (Rahasia columns included), writes the manifest and archived_at. No DELETE: the
-- online delete is a SECURITY DEFINER function owned by the D6 implementation issue (AR-04).

-- Reads manifests and requests, moves a request through its states, fills arsip_pulih. No SELECT on arsip_pulih:
-- expiry goes through fn_arsip_pulih_kedaluwarsa. Audit: INSERT only (the restore_arsip row).

-- The admin API creates restore requests (together with the minta_restore audit row, same transaction).
-- Column grant only: enough to find the HMAC key version of the objects in a range (nik_hmac_per_versi); never dek_terbungkus (Rahasia, AR-02c).

-- ================================================================ lock down function execution (again)
-- The F0 migration ends with ALTER DEFAULT PRIVILEGES ... IN SCHEMA public REVOKE EXECUTE ... FROM PUBLIC. A
-- schema-level default cannot subtract the built-in global "EXECUTE to PUBLIC", so it does not take effect; functions
-- added after F0 stayed executable by PUBLIC (found while testing F1, reported in the PR). Fix it here for good:
-- the global default for poolrouter_owner, then revoke on every function that exists now. F0 files are not edited.
ALTER DEFAULT PRIVILEGES REVOKE EXECUTE ON FUNCTIONS FROM PUBLIC;
DO $$
DECLARE
  f record;
BEGIN
  FOR f IN SELECT p.oid::regprocedure AS sig FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace
            WHERE n.nspname IN ('public', 'arsip_pulih') AND p.prokind = 'f'
              AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.objid = p.oid AND d.deptype = 'e')
              -- Only our own functions: a managed server (e.g. vendor control_* helpers in public) may hold
              -- functions we neither own nor may touch, and REVOKE on those fails outright.
              AND p.proowner = (SELECT oid FROM pg_roles WHERE rolname = current_user)
  LOOP
    EXECUTE format('REVOKE ALL ON FUNCTION %s FROM PUBLIC', f.sig);
  END LOOP;
END $$;
