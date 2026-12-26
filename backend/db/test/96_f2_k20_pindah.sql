-- F2 K-20 test (ADR-0014 D14; plan task 14): deactivating one account moves its requests to another active account.
-- Synthetic data only. Run after 95_f2_rute.sql. Every block runs in a transaction that is rolled back.
-- Fixture 05: provider 1, up-1 (30..01) on down-1 (40..01), admin1 (platform_admin). Each block adds a second account
-- (3f2e... ids) with a route to down-1.
\set ON_ERROR_STOP on

-- ================================================================ the shared predicate and the gate (D14 butir 3)
BEGIN;
INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian) VALUES
  ('3f2e0000-0000-7000-8000-000000000002', '20000000-0000-7000-8000-000000000001', 'up-k20-b', 1000);
-- a single route: nobody to move to
CREATE TEMP TABLE _r AS SELECT t.buat_request('{"status":"queued","attempt_count":1,"upstream_pool_id":"30000000-0000-7000-8000-000000000001"}') AS id;
SELECT t.ok(NOT fn_rute_aktif_lain('40000000-0000-7000-8000-000000000001', '30000000-0000-7000-8000-000000000001'),
  'D14: fn_rute_aktif_lain is false while the account is the only route');
INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) VALUES ('40000000-0000-7000-8000-000000000001', '3f2e0000-0000-7000-8000-000000000002');
SELECT t.ok(fn_rute_aktif_lain('40000000-0000-7000-8000-000000000001', '30000000-0000-7000-8000-000000000001'),
  'D14: fn_rute_aktif_lain is true with a second active route');
SELECT t.ok(fn_rute_aktif_lain('40000000-0000-7000-8000-000000000001', '3f2e0000-0000-7000-8000-000000000002'),
  'D14: ... and the other way round (up-1 is the other route of up-k20-b)');
-- the account is active: nothing to move yet
SELECT t.ok(NOT fn_upstream_bisa_pindah((SELECT id FROM _r)), 'D14: an active account never "can move"');
UPDATE upstream_pool SET aktif = false WHERE upstream_pool_id = '30000000-0000-7000-8000-000000000001';
SELECT t.ok(fn_upstream_bisa_pindah((SELECT id FROM _r)), 'D14: inactive account plus another active route can move');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM fn_entitas_nonaktif_pertama((SELECT id FROM _r))$q$) = 0,
  'D14: the gate no longer reports the inactive account (step 5) for a request that can move');
-- the other route switched off (route flag) or its account inactive: back to the F0 rule
UPDATE downstream_pool_rute SET aktif = false WHERE upstream_pool_id = '3f2e0000-0000-7000-8000-000000000002';
SELECT t.ok(NOT fn_upstream_bisa_pindah((SELECT id FROM _r)), 'D14: a switched-off route is not "another active route"');
SELECT t.ok((SELECT jenis = 'upstream_pool' AND cancel_reason = 'pool_nonaktif' FROM fn_entitas_nonaktif_pertama((SELECT id FROM _r))),
  'D14: ... so the gate reports the account again (F0 behaviour)');
UPDATE downstream_pool_rute SET aktif = true WHERE upstream_pool_id = '3f2e0000-0000-7000-8000-000000000002';
UPDATE upstream_pool SET aktif = false WHERE upstream_pool_id = '3f2e0000-0000-7000-8000-000000000002';
SELECT t.ok(NOT fn_upstream_bisa_pindah((SELECT id FROM _r)), 'D14: an inactive other account is not "another active route"');
UPDATE upstream_pool SET aktif = true WHERE upstream_pool_id = '3f2e0000-0000-7000-8000-000000000002';
-- the provider is inactive too: a request that can move is still closed for the provider (step 6 is untouched)
UPDATE provider SET aktif = false WHERE provider_id = '20000000-0000-7000-8000-000000000001';
SELECT t.ok((SELECT jenis = 'provider' AND cancel_reason = 'provider_nonaktif' FROM fn_entitas_nonaktif_pertama((SELECT id FROM _r))),
  'D14: an inactive provider still closes a request that could move between accounts');
ROLLBACK;

-- ================================================================ deactivation moves requests (D14 butir 1, 4)
-- up-1 has: a queued retry (attempt 1), a dispatched first attempt, a dispatched retry; plus a new queued request with no
-- account yet and an in_flight one. up-k20-b is the other active route.
BEGIN;
INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian) VALUES
  ('3f2e0000-0000-7000-8000-000000000002', '20000000-0000-7000-8000-000000000001', 'up-k20-b', 1000);
INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) VALUES ('40000000-0000-7000-8000-000000000001', '3f2e0000-0000-7000-8000-000000000002');
-- requests that earlier tests left waiting on up-1 are part of every number: the checks below compare with this baseline
CREATE TEMP TABLE _k0 AS SELECT akan_cancelled, akan_failed, akan_dipindah FROM fn_pratinjau_nonaktif('upstream_pool', '30000000-0000-7000-8000-000000000001');
CREATE TEMP TABLE _k AS SELECT
  t.buat_request('{"status":"queued","attempt_count":1,"upstream_pool_id":"30000000-0000-7000-8000-000000000001"}') AS antre_retry,
  t.buat_request('{"status":"queued"}') AS dispatched_baru,
  t.buat_request('{"status":"queued","attempt_count":1,"upstream_pool_id":"30000000-0000-7000-8000-000000000001"}') AS dispatched_retry,
  t.buat_request('{"status":"queued"}') AS baru,
  t.buat_request('{"status":"in_flight","attempt_count":1,"upstream_pool_id":"30000000-0000-7000-8000-000000000001"}') AS in_flight;
-- logs of the two retries (attempt 1), so the F0 close would have a final log
INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id, downstream_endpoint_id,
  provider_config_version, endpoint_config_version, nik, requested_at, status_akses, error_class, log_mode, worker_id)
  SELECT gen_random_uuid(), x.id, 1, '20000000-0000-7000-8000-000000000001', '30000000-0000-7000-8000-000000000001',
         '10000000-0000-7000-8000-000000000001', '50000000-0000-7000-8000-000000000001', 1, 1, '0000000000000081', now(),
         'gagal_provider', 'auth_ditolak', 'metadata_only', 'w1'
    FROM (SELECT antre_retry AS id FROM _k UNION ALL SELECT dispatched_retry FROM _k) x;
-- dispatch two of them (queued -> dispatched), as the dispatcher does
UPDATE request SET status = 'dispatched', dispatched_at = now(), upstream_pool_id = '30000000-0000-7000-8000-000000000001'
  WHERE request_id IN (SELECT dispatched_baru FROM _k UNION ALL SELECT dispatched_retry FROM _k);
INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor)
  SELECT x.id, 2, 'queued', 'dispatched', 'controller' FROM (SELECT dispatched_baru AS id FROM _k UNION ALL SELECT dispatched_retry FROM _k) x;

CREATE TEMP TABLE _kp AS SELECT akan_cancelled, akan_failed, akan_dipindah FROM fn_pratinjau_nonaktif('upstream_pool', '30000000-0000-7000-8000-000000000001');
SELECT t.ok((SELECT p.akan_cancelled = b.akan_cancelled AND p.akan_failed = b.akan_failed AND p.akan_dipindah = b.akan_dipindah + 3 FROM _kp p, _k0 b),
  'D14: the preview counts the three waiting requests as moved, none as cancelled or failed');
SELECT t.ok((SELECT akan_dipindah = 0 FROM fn_pratinjau_nonaktif('client', '10000000-0000-7000-8000-000000000001')),
  'D14: the preview of any other kind has akan_dipindah = 0');
CREATE TEMP TABLE _ka AS SELECT jumlah_cancelled, jumlah_failed, jumlah_dipindah
  FROM fn_nonaktifkan_entitas('upstream_pool', '30000000-0000-7000-8000-000000000001', '00000000-0000-7000-8000-000000000001', 'uji D14 pindah akun');
SELECT t.ok((SELECT a.jumlah_cancelled = p.akan_cancelled AND a.jumlah_failed = p.akan_failed AND a.jumlah_dipindah = p.akan_dipindah FROM _ka a, _kp p),
  'D14: the action equals the preview (EN-08)');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM request WHERE request_id IN (SELECT antre_retry FROM _k UNION ALL SELECT dispatched_baru FROM _k UNION ALL SELECT dispatched_retry FROM _k)
    AND status = 'queued'$q$) = 3, 'D14: all three are queued afterwards (a queued retry stays, dispatched ones go back)');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM request WHERE request_id IN (SELECT dispatched_baru FROM _k UNION ALL SELECT dispatched_retry FROM _k)
    AND upstream_pool_id = '30000000-0000-7000-8000-000000000001' AND attempt_count IN (0, 1)$q$) = 2,
  'D14: no attempt is made or refunded: attempt_count and the account of the last attempt are unchanged');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM request_status_history h WHERE h.objek_pemicu_id = '30000000-0000-7000-8000-000000000001'
    AND h.status_dari = 'dispatched' AND h.status_ke = 'queued' AND h.alasan = 'pool_nonaktif' AND h.aktor = '00000000-0000-7000-8000-000000000001'$q$) = 2,
  'D14: a history row dispatched -> queued, alasan pool_nonaktif, trigger object the account, actor the admin, for each dispatched request');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM request_status_history h WHERE h.request_id = (SELECT antre_retry FROM _k) AND h.seq > 1$q$) = 0,
  'D14: the queued request gets no history row');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM request WHERE request_id IN (SELECT baru FROM _k UNION ALL SELECT in_flight FROM _k) AND status IN ('queued', 'in_flight')$q$) = 2,
  'D14: a request with no account yet and an in-flight request are not touched');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM request WHERE status IN ('cancelled', 'failed') AND request_id IN (SELECT antre_retry FROM _k UNION ALL SELECT dispatched_baru FROM _k UNION ALL SELECT dispatched_retry FROM _k)$q$) = 0,
  'D14: nothing was closed');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM audit_konfigurasi a, _ka k WHERE a.entitas_jenis = 'upstream_pool' AND a.entitas_id = '30000000-0000-7000-8000-000000000001'
    AND a.jumlah_cancelled = k.jumlah_cancelled AND a.jumlah_failed = k.jumlah_failed AND a.jumlah_dipindah = k.jumlah_dipindah AND a.jumlah_dipindah >= 3$q$) = 1,
  'D14: the audit row carries the same numbers, jumlah_dipindah included');
-- the gate and the sweeper's predicate keep them: none of the three is a K-20 candidate
SELECT t.ok(t.hitung($q$SELECT count(*) FROM request r WHERE r.request_id IN (SELECT antre_retry FROM _k UNION ALL SELECT dispatched_baru FROM _k UNION ALL SELECT dispatched_retry FROM _k)
    AND EXISTS (SELECT 1 FROM fn_entitas_nonaktif_pertama(r.request_id))$q$) = 0,
  'D14: none of the three is a K-20 candidate for the gate while the other route is active');
ROLLBACK;

-- ================================================================ no other active account: the F0 behaviour (D14 butir 1, last sentence)
BEGIN;
CREATE TEMP TABLE _h0 AS SELECT akan_cancelled, akan_failed FROM fn_pratinjau_nonaktif('upstream_pool', '30000000-0000-7000-8000-000000000001');
CREATE TEMP TABLE _h AS SELECT
  t.buat_request('{"status":"queued","attempt_count":1,"upstream_pool_id":"30000000-0000-7000-8000-000000000001"}') AS antre_retry,
  t.buat_request('{"status":"queued"}') AS dispatched_baru;
INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id, downstream_endpoint_id,
  provider_config_version, endpoint_config_version, nik, requested_at, status_akses, error_class, log_mode, worker_id)
  SELECT gen_random_uuid(), antre_retry, 1, '20000000-0000-7000-8000-000000000001', '30000000-0000-7000-8000-000000000001',
         '10000000-0000-7000-8000-000000000001', '50000000-0000-7000-8000-000000000001', 1, 1, '0000000000000082', now(),
         'gagal_provider', 'auth_ditolak', 'metadata_only', 'w1' FROM _h;
UPDATE request SET status = 'dispatched', dispatched_at = now(), upstream_pool_id = '30000000-0000-7000-8000-000000000001'
  WHERE request_id = (SELECT dispatched_baru FROM _h);
INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor) SELECT dispatched_baru, 2, 'queued', 'dispatched', 'controller' FROM _h;
CREATE TEMP TABLE _hp AS SELECT akan_cancelled, akan_failed, akan_dipindah FROM fn_pratinjau_nonaktif('upstream_pool', '30000000-0000-7000-8000-000000000001');
SELECT t.ok((SELECT p.akan_cancelled = b.akan_cancelled + 1 AND p.akan_failed = b.akan_failed + 1 AND p.akan_dipindah = 0 FROM _hp p, _h0 b),
  'D14: a single route previews the F0 numbers and 0 moved');
CREATE TEMP TABLE _ha AS SELECT jumlah_cancelled, jumlah_failed, jumlah_dipindah
  FROM fn_nonaktifkan_entitas('upstream_pool', '30000000-0000-7000-8000-000000000001', '00000000-0000-7000-8000-000000000001', 'uji D14 satu rute');
SELECT t.ok((SELECT a.jumlah_cancelled = p.akan_cancelled AND a.jumlah_failed = p.akan_failed AND a.jumlah_dipindah = 0 FROM _ha a, _hp p),
  'D14: a single route closes as before and moves nothing, as previewed');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM request WHERE request_id = (SELECT dispatched_baru FROM _h) AND status = 'cancelled'$q$) = 1, 'D14: dispatched attempt 0 -> cancelled');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM request WHERE request_id = (SELECT antre_retry FROM _h) AND status = 'failed' AND failure_reason = 'objek_nonaktif'$q$) = 1, 'D14: waiting retry -> failed/objek_nonaktif');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM audit_konfigurasi WHERE entitas_jenis = 'upstream_pool' AND entitas_id = '30000000-0000-7000-8000-000000000001' AND jumlah_dipindah = 0$q$) = 1,
  'D14: the audit row of an upstream pool carries jumlah_dipindah = 0 when nothing moved');
ROLLBACK;

-- the same with a second route that is switched off: not "another active route"
BEGIN;
INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian) VALUES
  ('3f2e0000-0000-7000-8000-000000000002', '20000000-0000-7000-8000-000000000001', 'up-k20-b', 1000);
INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id, aktif) VALUES ('40000000-0000-7000-8000-000000000001', '3f2e0000-0000-7000-8000-000000000002', false);
CREATE TEMP TABLE _s AS SELECT t.buat_request('{"status":"queued"}') AS id;
UPDATE request SET status = 'dispatched', dispatched_at = now(), upstream_pool_id = '30000000-0000-7000-8000-000000000001' WHERE request_id = (SELECT id FROM _s);
INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor) SELECT id, 2, 'queued', 'dispatched', 'controller' FROM _s;
SELECT t.ok((SELECT jumlah_cancelled >= 1 AND jumlah_dipindah = 0
               FROM fn_nonaktifkan_entitas('upstream_pool', '30000000-0000-7000-8000-000000000001', '00000000-0000-7000-8000-000000000001', 'uji D14 sakelar rute')),
  'D14: with the other route switched off nothing is moved');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM request WHERE request_id = (SELECT id FROM _s) AND status = 'cancelled'$q$) = 1,
  'D14: ... the dispatched request is closed (cancelled)');
ROLLBACK;

-- ================================================================ only an upstream pool moves; the audit column (D14 butir 4)
BEGIN;
INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian) VALUES
  ('3f2e0000-0000-7000-8000-000000000002', '20000000-0000-7000-8000-000000000001', 'up-k20-b', 1000);
INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) VALUES ('40000000-0000-7000-8000-000000000001', '3f2e0000-0000-7000-8000-000000000002');
-- a request waiting on an account that was deactivated earlier, while its downstream pool has another active route ...
CREATE TEMP TABLE _c AS SELECT t.buat_request('{"status":"queued","attempt_count":1,"upstream_pool_id":"30000000-0000-7000-8000-000000000001"}') AS id;
INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id, downstream_endpoint_id,
  provider_config_version, endpoint_config_version, nik, requested_at, status_akses, error_class, log_mode, worker_id)
  SELECT gen_random_uuid(), id, 1, '20000000-0000-7000-8000-000000000001', '30000000-0000-7000-8000-000000000001',
         '10000000-0000-7000-8000-000000000001', '50000000-0000-7000-8000-000000000001', 1, 1, '0000000000000083', now(),
         'gagal_provider', 'auth_ditolak', 'metadata_only', 'w1' FROM _c;
UPDATE upstream_pool SET aktif = false WHERE upstream_pool_id = '30000000-0000-7000-8000-000000000001';
-- ... is closed all the same when its CLIENT is deactivated: the move rule belongs to the upstream pool action only
SELECT t.ok(t.hitung($q$SELECT count(*) FROM fn_nonaktifkan_entitas('client', '10000000-0000-7000-8000-000000000001', '00000000-0000-7000-8000-000000000001', 'uji D14 client')$q$) = 1,
  'D14: deactivating a client runs');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM request WHERE request_id = (SELECT id FROM _c) AND status = 'failed' AND failure_reason = 'objek_nonaktif'$q$) = 1,
  'D14: deactivating another kind closes the request as before (failed/objek_nonaktif)');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM audit_konfigurasi WHERE entitas_jenis = 'client' AND entitas_id = '10000000-0000-7000-8000-000000000001' AND jumlah_dipindah IS NULL$q$) = 1,
  'D14: jumlah_dipindah is NULL in the audit row of any other kind');
SAVEPOINT s;
SELECT t.gagal($$INSERT INTO audit_konfigurasi (audit_konfigurasi_id, pengguna_id, entitas_jenis, entitas_id, aksi, alasan, jumlah_cancelled, jumlah_failed, jumlah_dipindah)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-000000000001', 'client', '10000000-0000-7000-8000-000000000001', 'nonaktifkan', 'x', 0, 0, 1)$$, '23514',
  'D14: jumlah_dipindah may only be set for entitas_jenis = upstream_pool');
ROLLBACK TO s;
SELECT t.gagal($$INSERT INTO audit_konfigurasi (audit_konfigurasi_id, pengguna_id, entitas_jenis, entitas_id, aksi, alasan, jumlah_cancelled, jumlah_failed, jumlah_dipindah)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-000000000001', 'upstream_pool', '30000000-0000-7000-8000-000000000001', 'nonaktifkan', 'x', 0, 0, -1)$$, '23514',
  'D14: jumlah_dipindah is never negative');
ROLLBACK;
