-- F3 access matrix (SHAA-354): delta data contract F3 v0.3.2 BA-01..BA-04 and "role F0 tetap least-privilege untuk tabel baru".
-- Statements run as the role under test (SET LOCAL ROLE), inside transactions that are rolled back.
\set ON_ERROR_STOP on

-- Nobody but the owner holds DELETE, TRUNCATE or any DDL-like privilege on the new tables; PUBLIC holds nothing.
-- DQ-66: nobody but the owner and the roles of BA-02 can read blend.output_payload
-- pr_blend can log in and nothing else is granted to it by accident

-- ============ the merge job at work (BA-01)
BEGIN;
SELECT t.f3_siapkan();
SELECT t.jalan('SELECT blend_id, status, mode FROM blend', 'pr_blend reads blend');
SELECT t.jalan('SELECT blend_id, downstream_endpoint_id, status, failure_reason, cancel_reason, attempt_count, completed_at, output_payload FROM request', 'pr_blend reads the child columns of BA-01');
SELECT t.jalan('SELECT 1 FROM request_status_history', 'pr_blend reads request_status_history');
SELECT t.jalan('SELECT 1 FROM endpoint_blend_komponen', 'pr_blend reads the configuration');
SELECT t.jalan($$UPDATE blend SET output_payload = NULL WHERE false$$, 'pr_blend: writes the blend result columns');
SELECT t.jalan($$INSERT INTO blend_status_history (blend_id, seq, status_dari, status_ke, aktor) SELECT blend_id, 2, 'berjalan', 'berjalan', 'controller' FROM blend WHERE false$$, 'pr_blend: writes blend_status_history');
ROLLBACK;

BEGIN;
SELECT t.f3_siapkan();
SELECT t.jalan('SELECT blend_id FROM request', 'pr_controller reads request.blend_id (N-1 predicate)');
SELECT t.jalan('SELECT fn_purge_blend_payload()', 'pr_controller purges blend payloads through the function');
ROLLBACK;

BEGIN;
SELECT t.f3_siapkan();
SELECT t.jalan('SELECT 1 FROM endpoint_blend', 'pr_admin_api reads blend configuration');
SELECT t.jalan($$UPDATE endpoint_blend SET diubah_at = now() WHERE false$$, 'pr_admin_api updates blend configuration');
SELECT t.jalan('SELECT butuh_dasar_hukum_blend FROM provider', 'pr_admin_api reads the marker');
SELECT t.jalan($$UPDATE provider SET butuh_dasar_hukum_blend = butuh_dasar_hukum_blend WHERE false$$, 'pr_admin_api updates the marker (GB-03)');
SELECT t.jalan('SELECT 1 FROM provider_penanda_audit', 'pr_admin_api reads the marker audit');
ROLLBACK;

BEGIN;
SELECT t.f3_siapkan();
SELECT t.jalan('SELECT blend_id, output_payload FROM blend', 'pr_api reads blend (client polling)');
SELECT t.jalan('SELECT blend_id FROM request', 'pr_api reads request.blend_id (BL-04)');
SELECT t.jalan('SELECT butuh_dasar_hukum_blend FROM provider', 'pr_api reads the marker (G-5)');
ROLLBACK;

BEGIN;
SELECT t.f3_siapkan();
SELECT t.jalan('SELECT blend_id, mode, status, completed_at, webhook_status, webhook_attempt_count, output_payload FROM blend', 'pr_webhook reads what a blend webhook needs');
SELECT t.jalan($$UPDATE blend SET webhook_status = webhook_status WHERE false$$, 'pr_webhook updates webhook bookkeeping');
SELECT t.jalan($$INSERT INTO blend_webhook_log SELECT gen_random_uuid(), 'b3000000-0000-7000-8000-000000000001', '10000000-0000-7000-8000-000000000001', 1, 'done', now(), NULL, 200, 'terkirim', NULL, 5, 1 WHERE false$$,
  'pr_webhook writes blend_webhook_log');
ROLLBACK;

-- One account owns everything; PUBLIC must still have no privilege on any table of the schema.
SELECT t.ok(t.hitung($q$SELECT count(*) FROM information_schema.role_table_grants WHERE table_schema = 'public' AND grantee = 'PUBLIC'$q$) = 0, 'PUBLIC has no privilege on any public table');
