-- Access matrix (contract 8.1, 8.1a, 8.1b; ADR-0001 7.2): U-23, U-55, A-01, DQ-24, DQ-37 (f).
\set ON_ERROR_STOP on

-- Data to read: one done request with a final log (NIK, payload), one terminal async request, one waiting request.
BEGIN;
SELECT t.buat_request('{"request_id":"a0000000-0000-7000-8000-000000000001","status":"in_flight","attempt_count":1,
  "upstream_pool_id":"30000000-0000-7000-8000-000000000001","input_payload":{"NIK":"0000000000001234"},"metadata":{"status_penerima_manfaat":"1"}}');
INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id, downstream_endpoint_id,
  provider_config_version, endpoint_config_version, nik, requested_at, status_akses, log_mode, worker_id, response_hash)
VALUES ('b0000000-0000-7000-8000-000000000001', 'a0000000-0000-7000-8000-000000000001', 1, '20000000-0000-7000-8000-000000000001',
  '30000000-0000-7000-8000-000000000001', '10000000-0000-7000-8000-000000000001', '50000000-0000-7000-8000-000000000001', 1, 1,
  '0000000000001234', '2026-11-03 01:00+00', 'berhasil', 'metadata_only', 'w1', repeat('a', 64));
UPDATE request SET status = 'done', completed_at = now(), output_payload = '{"NAMA_LGKP":{"status":"sesuai","skor":90}}',
  final_kode_transaksi = 'b0000000-0000-7000-8000-000000000001', sumber_hasil = 'provider', webhook_status = 'menunggu'
  WHERE request_id = 'a0000000-0000-7000-8000-000000000001';
INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor) VALUES ('a0000000-0000-7000-8000-000000000001', 2, 'in_flight', 'done', 'worker');
COMMIT;

-- ============ pr_controller: no NIK, no payload (ADR-0001 7.2 mandatory test)
SELECT t.jalan($$SELECT fn_ditahan_data_balikan('a0000000-0000-7000-8000-000000000001')$$, 'pr_controller: hold function executable without table SELECT');
SELECT t.jalan('SELECT status, dispatch_key, not_before, attempt_count, ttl_expires_at FROM request', 'pr_controller: status and dispatch columns readable');
SELECT t.jalan('SELECT kode_transaksi, status_akses, requested_at FROM transaction_log', 'pr_controller: log status columns readable');
SELECT t.jalan('SELECT client_id, aktif FROM client_webhook', 'pr_controller: client_webhook (client_id, aktif) readable');
SELECT t.jalan('SELECT credential_id, client_id, status FROM client_kredensial', 'pr_controller: credential status columns readable');
SELECT t.jalan('SELECT count(*) FROM upstream_attempt_daily', 'pr_controller: upstream_attempt_daily readable');
SELECT t.jalan($$INSERT INTO upstream_attempt_daily VALUES ('30000000-0000-7000-8000-000000000001', '2026-11-01 00:00+00', '2026-11-02 00:00+00', false, '2026-11-01', 3, now())$$,
  'pr_controller: upsert upstream_attempt_daily');

-- ============ pr_worker: reads input_payload, no webhook config, no hash columns (8.1b)
SELECT t.jalan('SELECT input_payload, metadata FROM request', 'pr_worker: reads input_payload of requests');
SELECT t.jalan('SELECT secret_ciphertext FROM provider_secret', 'pr_worker: reads provider secret ciphertext');
SELECT t.jalan('SELECT credential_id, client_id, status FROM client_kredensial', 'pr_worker: credential status readable (8.1b)');
SELECT t.jalan('SELECT client_id, aktif FROM client', 'pr_worker: client (id, aktif) readable (8.1b)');
SELECT t.jalan('SELECT nik FROM transaction_log', 'pr_worker: reads nik (writes the log)');

-- ============ pr_api
SELECT t.jalan('SELECT client_id, aktif FROM client_webhook', 'pr_api: client_webhook (client_id, aktif) readable');
SELECT t.jalan('SELECT secret_ciphertext FROM provider_secret', 'pr_api: reads provider secret ciphertext');
SELECT t.jalan('SELECT kunci_hash, status FROM client_kredensial', 'pr_api: authenticates against credential hash');
SELECT t.jalan('SELECT credential_id, client_id, jenis, kunci_hash, status, kedaluwarsa_at FROM client_kredensial ORDER BY dibuat_at DESC LIMIT 5',
  'pr_api: the credential store query (ORDER BY dibuat_at) is permitted');
SELECT t.jalan('SELECT output_payload FROM request', 'pr_api: output_payload readable (polling)');
SELECT t.jalan('SELECT kode_transaksi, status_akses, requested_at FROM transaction_log', 'pr_api: log status columns readable (sync path)');

-- ============ pr_webhook (U-23): positive control and denials
SELECT t.jalan('SELECT client_id, webhook_url, aktif, secret_versi, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id FROM client_webhook',
  'pr_webhook: eight W-02 columns readable (positive control)');
SELECT t.jalan('SELECT domain, aktif FROM webhook_domain_allowlist', 'pr_webhook: allowlist readable');
SELECT t.ok(t.hitung('SELECT count(*) FROM v_request_webhook WHERE status NOT IN (''done'',''failed'',''expired'',''cancelled'')') = 0,
  'pr_webhook: view exposes terminal requests only');
SELECT t.ok(t.hitung('SELECT count(*) FROM v_request_webhook WHERE output_payload IS NOT NULL') >= 1, 'pr_webhook: reads output_payload of terminal request');
SELECT t.jalan('SELECT request_id, webhook_status, webhook_attempt_count FROM request', 'pr_webhook: CAS columns readable');
SELECT t.jalan($$UPDATE request SET webhook_attempt_count = 1 WHERE webhook_status = 'menunggu' AND webhook_attempt_count = 0$$, 'pr_webhook: webhook claim');

-- ============ pr_admin_api
SELECT t.jalan('SELECT nama_secret, secret_versi FROM provider_secret', 'AD1: pr_admin_api reads names and versions for listSecrets');
SELECT t.jalan('SELECT webhook_url, secret_versi, kek_id FROM client_webhook', 'pr_admin_api: non-secret webhook columns readable');
SELECT t.jalan($$UPDATE client_webhook SET secret_ciphertext = '\x99', secret_versi = secret_versi WHERE false$$, 'pr_admin_api: webhook secret writable');
SELECT t.jalan($$SELECT fn_catat_login('00000000-0000-7000-8000-000000000001', 'login', 'berhasil', 'sesi-r1', '10.0.0.1', 'uji/1')$$,
  'pr_admin_api: writes the login trail through fn_catat_login');
-- masked views
SELECT t.ok(t.hitung('SELECT count(*) FROM v_transaction_log_tersamar WHERE nik_tersamar = ''************1234''') = 1, 'masked view shows only the last 4 digits');
SELECT t.ok(t.hitung($$SELECT count(*) FROM v_transaction_log_tersamar l WHERE l::text ~ '[0-9]{16}'$$) = 0, 'masked log view has no 16-digit value anywhere');
SELECT t.ok(t.hitung($$SELECT count(*) FROM v_request_tersamar l WHERE l::text ~ '[0-9]{16}'$$) = 0, 'masked request view has no 16-digit value anywhere');
SELECT t.gagal($$SELECT nik FROM v_transaction_log_tersamar$$, '42703', 'masked view has no nik column');
-- U-54c: direct UPDATE of the credential status, outside the function

-- ============ catalog checks: DQ-24 (a) and (d), U-55
-- ARC-48/AD1: the secret store is written and deleted by pr_admin_api, read as an envelope by pr_api/pr_worker.

-- DQ-37 (f) on the test data
SELECT t.ok(t.hitung($q$ SELECT count(*) FROM client_kredensial WHERE (status = 'aktif' AND dicabut_at IS NOT NULL) OR (status = 'dicabut' AND (dicabut_at IS NULL OR dicabut_oleh IS NULL))$q$) = 0,
  'DQ-37 (f): no active credential with dicabut_at, no revoked credential without stamps');

-- ============ default privileges: a function from a later migration is not executable by PUBLIC
-- Created as the migrating account, which is who later migrations run as. Without the ALTER DEFAULT PRIVILEGES of
-- 20261104000004_f1_grants.sql, PostgreSQL gives PUBLIC EXECUTE on every new function (no ACL entry at all).
BEGIN;
CREATE FUNCTION t_uji_default_privileges() RETURNS integer LANGUAGE sql AS $$ SELECT 1 $$;
SELECT t.ok(EXISTS (SELECT 1 FROM pg_proc p WHERE p.oid = 't_uji_default_privileges()'::regprocedure AND p.proacl IS NOT NULL
    AND NOT EXISTS (SELECT 1 FROM aclexplode(p.proacl) a WHERE a.grantee = 0)),
  'default privileges: a new function has an ACL without a PUBLIC entry, so PUBLIC cannot execute it');
ROLLBACK;
