-- F2 schema test (ADR-0014 D1, D2, D3; plan task 1): route strategy, priority, weight and soft switch, one provider for
-- a multi-route pool, the per-account secret override, the antre booking column and the account health settings.
-- Synthetic data only. Run after 55_f1_constraints.sql (t.gagal_commit, t.jalan_commit). Every block runs in a transaction
-- that is rolled back. Fixture 05: provider 1 (dukcapil-sintetis), provider 2 (provider-lain), up-1 (provider 1) on down-1,
-- ep-1 (provider 1) on down-1, secret PASSWORD, admin1.
\set ON_ERROR_STOP on

-- ================================================================ defaults of existing rows (D1 butir 8, R-1)
BEGIN;
SELECT t.ok(t.hitung($q$SELECT count(*) FROM downstream_pool_rute
    WHERE downstream_pool_id = '40000000-0000-7000-8000-000000000001' AND upstream_pool_id = '30000000-0000-7000-8000-000000000001'
      AND prioritas_rute = 1 AND bobot = 1 AND aktif$q$) = 1,
  'D1: an existing route reads back prioritas_rute = 1, bobot = 1, aktif = true');
SELECT t.ok((SELECT strategi_rute FROM downstream_pool WHERE downstream_pool_id = '40000000-0000-7000-8000-000000000001') = 'urutan',
  'D1: an existing downstream pool reads back strategi_rute = urutan');
SELECT t.gagal($$UPDATE downstream_pool SET strategi_rute = 'acak' WHERE downstream_pool_id = '40000000-0000-7000-8000-000000000001'$$, '23514',
  'D1: strategi_rute is one of urutan, round_robin, berbobot');
SELECT t.jalan($$UPDATE downstream_pool SET strategi_rute = 'round_robin' WHERE downstream_pool_id = '40000000-0000-7000-8000-000000000001'$$,
  'D1: round_robin is accepted');
SELECT t.jalan($$UPDATE downstream_pool SET strategi_rute = 'berbobot' WHERE downstream_pool_id = '40000000-0000-7000-8000-000000000001'$$,
  'D1: berbobot is accepted');
SELECT t.gagal($$UPDATE downstream_pool_rute SET prioritas_rute = 0$$, '23514', 'D1: prioritas_rute starts at 1');
SELECT t.gagal($$UPDATE downstream_pool_rute SET prioritas_rute = 101$$, '23514', 'D1: prioritas_rute ends at 100');
SELECT t.jalan($$UPDATE downstream_pool_rute SET prioritas_rute = 100$$, 'D1: prioritas_rute = 100 is accepted');
SELECT t.gagal($$UPDATE downstream_pool_rute SET bobot = 0$$, '23514', 'D1: bobot starts at 1');
SELECT t.gagal($$UPDATE downstream_pool_rute SET bobot = 1001$$, '23514', 'D1: bobot ends at 1000');
SELECT t.jalan($$UPDATE downstream_pool_rute SET bobot = 1000$$, 'D1: bobot = 1000 is accepted');
SELECT t.gagal($$UPDATE downstream_pool_rute SET aktif = NULL$$, '23502', 'D1: aktif is never NULL');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM pg_indexes WHERE indexname = 'request_antre_upool_idx'
    AND indexdef LIKE '%antre_upstream_pool_id%' AND indexdef LIKE '%queued%' AND indexdef LIKE '%dispatched%'$q$) = 1,
  'D1 butir 7: the partial index on antre_upstream_pool_id covers queued and dispatched');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid
    WHERE c.relname = 'request_antre_upool_idx' AND i.indisvalid AND i.indisready$q$) = 1,
  'D1 butir 7: the index built CONCURRENTLY (20261126000010) is valid');
-- B1: the FK and both CHECKs on `request` are added NOT VALID, so the migration never scans the table under ACCESS EXCLUSIVE.
-- They are enforced for new and changed rows all the same (the D1.7 blocks below).
SELECT t.ok(t.hitung($q$SELECT count(*) FROM pg_constraint
    WHERE conrelid = 'request'::regclass AND NOT convalidated
      AND conname IN ('request_antre_upstream_pool_id_fkey', 'chk_antre_async', 'chk_antre_rejected')$q$) = 3,
  'D1 butir 7: the booking FK and both CHECKs are NOT VALID (no table scan under ACCESS EXCLUSIVE)');
ROLLBACK;

-- ================================================================ one provider for a multi-route pool (D1 butir 6)
-- A second route to an upstream pool of another provider is refused at commit.
BEGIN;
INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian) VALUES
  ('3f200000-0000-7000-8000-000000000001', '20000000-0000-7000-8000-000000000002', 'up-f2-prov2', 1000),
  ('3f200000-0000-7000-8000-000000000002', '20000000-0000-7000-8000-000000000001', 'up-f2-prov1', 1000);
SAVEPOINT s;
SELECT t.gagal_commit($$INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id)
  VALUES ('40000000-0000-7000-8000-000000000001', '3f200000-0000-7000-8000-000000000001')$$, '23000',
  'D1.6: a second route to an upstream pool of another provider is refused at commit');
ROLLBACK TO s;
SELECT t.jalan_commit($$INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id)
  VALUES ('40000000-0000-7000-8000-000000000001', '3f200000-0000-7000-8000-000000000002')$$,
  'D1.6: a second route to an upstream pool of the same provider is accepted');
ROLLBACK;

-- Constraint triggers are deferred: the statements may pass through a mixed state as long as the commit is clean.
BEGIN;
INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian) VALUES
  ('3f200000-0000-7000-8000-000000000001', '20000000-0000-7000-8000-000000000002', 'up-f2-prov2', 1000);
INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) VALUES
  ('40000000-0000-7000-8000-000000000001', '3f200000-0000-7000-8000-000000000001');
DELETE FROM downstream_pool_rute
 WHERE downstream_pool_id = '40000000-0000-7000-8000-000000000001' AND upstream_pool_id = '30000000-0000-7000-8000-000000000001';
SELECT t.jalan('SET CONSTRAINTS ALL IMMEDIATE', 'D1.6: a mixed state that is gone before the commit is accepted');
ROLLBACK;

-- An endpoint moved to a pool with two routes of another provider is refused at commit.
BEGIN;
INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian) VALUES
  ('3f200000-0000-7000-8000-000000000011', '20000000-0000-7000-8000-000000000002', 'up-f2-a', 1000),
  ('3f200000-0000-7000-8000-000000000012', '20000000-0000-7000-8000-000000000002', 'up-f2-b', 1000);
INSERT INTO downstream_pool (downstream_pool_id, nama, prioritas) VALUES ('4f200000-0000-7000-8000-000000000001', 'down-f2-two', 1);
INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) VALUES
  ('4f200000-0000-7000-8000-000000000001', '3f200000-0000-7000-8000-000000000011'),
  ('4f200000-0000-7000-8000-000000000001', '3f200000-0000-7000-8000-000000000012');
SELECT t.jalan_commit($$SELECT 1$$, 'D1.6: a pool with two routes of one provider and no endpoint is accepted');
SELECT t.gagal_commit($$UPDATE downstream_endpoint SET downstream_pool_id = '4f200000-0000-7000-8000-000000000001'
  WHERE downstream_endpoint_id = '50000000-0000-7000-8000-000000000001'$$, '23000',
  'D1.6: an endpoint of provider 1 moved to a two-route pool of provider 2 is refused at commit');
ROLLBACK;

-- An upstream pool that changes provider under a multi-route pool is refused at commit.
BEGIN;
INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian) VALUES
  ('3f200000-0000-7000-8000-000000000002', '20000000-0000-7000-8000-000000000001', 'up-f2-prov1', 1000);
INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) VALUES
  ('40000000-0000-7000-8000-000000000001', '3f200000-0000-7000-8000-000000000002');
SELECT t.jalan_commit($$SELECT 1$$, 'D1.6: two routes of provider 1 under an endpoint of provider 1 are accepted');
SELECT t.gagal_commit($$UPDATE upstream_pool SET provider_id = '20000000-0000-7000-8000-000000000002'
  WHERE upstream_pool_id = '3f200000-0000-7000-8000-000000000002'$$, '23000',
  'D1.6: moving one account of a two-route pool to another provider is refused at commit');
ROLLBACK;

-- An endpoint that changes provider under a multi-route pool is refused at commit.
BEGIN;
INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian) VALUES
  ('3f200000-0000-7000-8000-000000000002', '20000000-0000-7000-8000-000000000001', 'up-f2-prov1', 1000);
INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) VALUES
  ('40000000-0000-7000-8000-000000000001', '3f200000-0000-7000-8000-000000000002');
SELECT t.gagal_commit($$UPDATE downstream_endpoint SET provider_id = '20000000-0000-7000-8000-000000000002'
  WHERE downstream_endpoint_id = '50000000-0000-7000-8000-000000000001'$$, '23000',
  'D1.6: an endpoint that changes provider under a two-route pool is refused at commit');
ROLLBACK;

-- R-1: a single-route pool is not checked, so what is legal today stays legal.
BEGIN;
INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian) VALUES
  ('3f200000-0000-7000-8000-000000000001', '20000000-0000-7000-8000-000000000002', 'up-f2-prov2', 1000);
INSERT INTO downstream_pool (downstream_pool_id, nama, prioritas) VALUES ('4f200000-0000-7000-8000-000000000002', 'down-f2-one', 1);
INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) VALUES
  ('4f200000-0000-7000-8000-000000000002', '3f200000-0000-7000-8000-000000000001');
SELECT t.jalan_commit($$UPDATE downstream_endpoint SET downstream_pool_id = '4f200000-0000-7000-8000-000000000002'
  WHERE downstream_endpoint_id = '50000000-0000-7000-8000-000000000001'$$,
  'R-1: an endpoint of provider 1 on a single-route pool of provider 2 is accepted');
SELECT t.jalan_commit($$UPDATE upstream_pool SET provider_id = '20000000-0000-7000-8000-000000000002'
  WHERE upstream_pool_id = '30000000-0000-7000-8000-000000000001'$$,
  'R-1: the upstream pool of a single-route pool can change provider');
SELECT t.jalan_commit($$UPDATE downstream_pool_rute SET prioritas_rute = 7, bobot = 3, aktif = false$$,
  'R-1: the route attributes of single-route pools can be edited');
ROLLBACK;

-- The commit-time check takes one advisory lock first (N3): two concurrent commits are serialised. The interleaving itself
-- is tested in db/test/run.sh with two sessions; here only that firing the trigger takes the lock.
BEGIN;
SELECT t.ok(t.hitung($q$SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND pid = pg_backend_pid()$q$) = 0,
  'D1.6: no advisory lock before a route changes');
UPDATE downstream_pool_rute SET upstream_pool_id = upstream_pool_id;
SET CONSTRAINTS ALL IMMEDIATE;
SELECT t.ok(t.hitung($q$SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND pid = pg_backend_pid() AND granted$q$) = 1,
  'D1.6: the one-provider check holds one advisory lock until the end of the transaction');
ROLLBACK;

-- fn_rute_provider_cocok is the single place that states the rule.
BEGIN;
SELECT t.ok(fn_rute_provider_cocok('40000000-0000-7000-8000-000000000001'), 'D1.6: a one-route pool always matches');
SELECT t.ok(fn_rute_provider_cocok(gen_random_uuid()), 'D1.6: a pool without routes matches');
SELECT t.ok(NOT EXISTS (SELECT 1 FROM pg_proc p, aclexplode(coalesce(p.proacl, acldefault('f', p.proowner))) a
    WHERE p.proname IN ('fn_rute_provider_cocok', 'tg_rute_satu_provider', 'tg_konfigurasi_rute') AND a.grantee = 0),
  'the new functions are not executable by PUBLIC');
ROLLBACK;

-- ================================================================ request.antre_upstream_pool_id (D1 butir 7)
BEGIN;
SAVEPOINT s;
SELECT t.jalan($$SELECT t.buat_request('{"mode":"async","status":"queued","antre_upstream_pool_id":"30000000-0000-7000-8000-000000000001"}')$$,
  'D1.7: a queued async request can carry a booking');
ROLLBACK TO s;
SELECT t.jalan($$SELECT t.buat_request('{"mode":"sync","status":"in_flight","attempt_count":1,"dispatch_key":null,"ttl_expires_at":null}')$$,
  'D1.7 control: a sync request without a booking is accepted');
ROLLBACK TO s;
SELECT t.gagal($$SELECT t.buat_request('{"mode":"sync","status":"in_flight","attempt_count":1,"dispatch_key":null,"ttl_expires_at":null,
  "antre_upstream_pool_id":"30000000-0000-7000-8000-000000000001"}')$$, '23514', 'D1.7: a sync request never carries a booking (chk_antre_async)');
ROLLBACK TO s;
SELECT t.jalan($$SELECT t.buat_request('{"status":"rejected","reject_reason":"kuota_habis","reject_http_status":429,"attempt_count":0,
  "completed_at":"2026-11-03T00:00:00Z"}')$$, 'D1.7 control: a rejected request without a booking is accepted');
ROLLBACK TO s;
SELECT t.gagal($$SELECT t.buat_request('{"status":"rejected","reject_reason":"kuota_habis","reject_http_status":429,"attempt_count":0,
  "completed_at":"2026-11-03T00:00:00Z","antre_upstream_pool_id":"30000000-0000-7000-8000-000000000001"}')$$, '23514',
  'D1.7: a rejected request never carries a booking (chk_antre_rejected)');
ROLLBACK TO s;
SELECT t.gagal($$SELECT t.buat_request('{"antre_upstream_pool_id":"3f200000-0000-7000-8000-0000000000ff"}')$$, '23503',
  'D1.7: the booking names an existing upstream pool');
ROLLBACK;

-- ================================================================ upstream_pool_secret (D2)
BEGIN;
INSERT INTO upstream_pool_secret (upstream_pool_id, nama_secret, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, diubah_oleh)
VALUES ('30000000-0000-7000-8000-000000000001', 'PASSWORD', '\xaa', decode(repeat('bb', 60), 'hex'), decode(repeat('cc', 12), 'hex'), 'kek-1',
        '00000000-0000-7000-8000-000000000001');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM upstream_pool_secret WHERE secret_versi = 1$q$) = 1, 'D2: an override starts at version 1');
SAVEPOINT s;
SELECT t.gagal($$DELETE FROM provider_secret WHERE nama_secret = 'PASSWORD'$$, '23503',
  'D2: DELETE FROM provider_secret fails for a name that an upstream pool overrides');
ROLLBACK TO s;
SELECT t.gagal($$INSERT INTO upstream_pool_secret (upstream_pool_id, nama_secret, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, diubah_oleh)
  VALUES ('30000000-0000-7000-8000-000000000001', 'PASSWORD', '\xaa', decode(repeat('bb', 60), 'hex'), decode(repeat('cc', 12), 'hex'), 'kek-1',
          '00000000-0000-7000-8000-000000000001')$$, '23505', 'D2: one override per (upstream pool, name)');
ROLLBACK TO s;
SELECT t.gagal($$INSERT INTO upstream_pool_secret (upstream_pool_id, nama_secret, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, diubah_oleh)
  VALUES ('30000000-0000-7000-8000-000000000001', 'TIDAK_ADA', '\xaa', decode(repeat('bb', 60), 'hex'), decode(repeat('cc', 12), 'hex'), 'kek-1',
          '00000000-0000-7000-8000-000000000001')$$, '23503', 'D2: an override needs the global name');
ROLLBACK TO s;
SELECT t.gagal($$INSERT INTO upstream_pool_secret (upstream_pool_id, nama_secret, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, diubah_oleh)
  VALUES ('3f200000-0000-7000-8000-0000000000ff', 'PASSWORD', '\xaa', decode(repeat('bb', 60), 'hex'), decode(repeat('cc', 12), 'hex'), 'kek-1',
          '00000000-0000-7000-8000-000000000001')$$, '23503', 'D2: an override needs the upstream pool');
ROLLBACK TO s;
UPDATE upstream_pool_secret SET secret_versi = 2;
SELECT t.gagal($$UPDATE upstream_pool_secret SET secret_dek_terbungkus = decode(repeat('bb', 59), 'hex')$$, '23514', 'D2: the wrapped DEK is 60 bytes');
SELECT t.gagal($$UPDATE upstream_pool_secret SET secret_nonce = decode(repeat('cc', 11), 'hex')$$, '23514', 'D2: the nonce is 12 bytes');
SELECT t.gagal($$UPDATE upstream_pool_secret SET secret_ciphertext = '\x'$$, '23514', 'D2: the ciphertext is not empty');
SELECT t.gagal($$UPDATE upstream_pool_secret SET kek_id = '  '$$, '23514', 'D2: the KEK id is not blank');
SELECT t.gagal($$UPDATE upstream_pool_secret SET secret_versi = 0$$, '23514', 'D2: the version starts at 1');
DELETE FROM upstream_pool_secret;
SELECT t.jalan($$DELETE FROM provider_secret WHERE nama_secret = 'PASSWORD'$$, 'D2: a name without an override can be deleted');
ROLLBACK;

-- audit_konfigurasi knows the new entity kind and still refuses an unknown one (D2 butir 8).
BEGIN;
SAVEPOINT s;
SELECT t.jalan($$INSERT INTO audit_konfigurasi (audit_konfigurasi_id, pengguna_id, entitas_jenis, entitas_id, aksi, nilai_baru, alasan)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-000000000001', 'upstream_pool_secret', '30000000-0000-7000-8000-000000000001', 'ubah',
          '{"nama_secret":"PASSWORD","secret_versi":2}', 'ganti kunci akun')$$, 'D2.8: audit_konfigurasi accepts entitas_jenis = upstream_pool_secret');
ROLLBACK TO s;
SELECT t.gagal($$INSERT INTO audit_konfigurasi (audit_konfigurasi_id, pengguna_id, entitas_jenis, entitas_id, aksi, alasan)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-000000000001', 'tidak_dikenal', NULL, 'ubah', 'x')$$, '23514',
  'D2.8: audit_konfigurasi still refuses an unknown entitas_jenis');
SELECT t.jalan($$INSERT INTO audit_konfigurasi (audit_konfigurasi_id, pengguna_id, entitas_jenis, entitas_id, aksi, alasan)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-000000000001', 'endpoint_blend', NULL, 'ubah', 'x')$$,
  'D2.8: the older entity kinds (F3 endpoint_blend, F4 provider_secret) are still accepted');
SELECT t.jalan($$INSERT INTO audit_konfigurasi (audit_konfigurasi_id, pengguna_id, entitas_jenis, entitas_id, aksi, alasan)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-000000000001', 'provider_secret', NULL, 'ubah', 'x')$$,
  'D2.8: provider_secret is still accepted');
ROLLBACK;

-- ================================================================ account health settings (D3 butir 4)
BEGIN;
SELECT t.ok(t.hitung($q$SELECT count(*) FROM konfigurasi_platform WHERE
    (kunci, nilai) IN (('akun_istirahat_bawaan_detik', '30'::jsonb), ('akun_istirahat_maks_detik', '3600'::jsonb),
                       ('akun_istirahat_kuota_provider_detik', '3600'::jsonb), ('akun_ambang_gagal_beruntun', '5'::jsonb),
                       ('akun_buka_dasar_detik', '30'::jsonb), ('akun_buka_auth_detik', '300'::jsonb), ('akun_buka_maks_detik', '1800'::jsonb))$q$) = 7,
  'D3.4: the seven account health settings are seeded with the ADR defaults');
SAVEPOINT s;
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '0'::jsonb WHERE kunci = 'akun_ambang_gagal_beruntun'$$, '23514',
  'D3.4: akun_ambang_gagal_beruntun = 0 is refused');
ROLLBACK TO s;
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '101'::jsonb WHERE kunci = 'akun_ambang_gagal_beruntun'$$, '23514',
  'D3.4: akun_ambang_gagal_beruntun = 101 is refused');
ROLLBACK TO s;
SELECT t.jalan($$UPDATE konfigurasi_platform SET nilai = '1'::jsonb WHERE kunci = 'akun_ambang_gagal_beruntun'$$, 'D3.4: the lower bound 1 is accepted');
SELECT t.jalan($$UPDATE konfigurasi_platform SET nilai = '100'::jsonb WHERE kunci = 'akun_ambang_gagal_beruntun'$$, 'D3.4: the upper bound 100 is accepted');
ROLLBACK TO s;
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '0'::jsonb WHERE kunci = 'akun_istirahat_bawaan_detik'$$, '23514', 'D3.4: akun_istirahat_bawaan_detik starts at 1');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '3601'::jsonb WHERE kunci = 'akun_istirahat_bawaan_detik'$$, '23514', 'D3.4: akun_istirahat_bawaan_detik ends at 3600');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '59'::jsonb WHERE kunci = 'akun_istirahat_maks_detik'$$, '23514', 'D3.4: akun_istirahat_maks_detik starts at 60');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '86401'::jsonb WHERE kunci = 'akun_istirahat_maks_detik'$$, '23514', 'D3.4: akun_istirahat_maks_detik ends at 86400');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '59'::jsonb WHERE kunci = 'akun_istirahat_kuota_provider_detik'$$, '23514', 'D3.4: akun_istirahat_kuota_provider_detik starts at 60');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '86401'::jsonb WHERE kunci = 'akun_istirahat_kuota_provider_detik'$$, '23514', 'D3.4: akun_istirahat_kuota_provider_detik ends at 86400');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '4'::jsonb WHERE kunci = 'akun_buka_dasar_detik'$$, '23514', 'D3.4: akun_buka_dasar_detik starts at 5');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '3601'::jsonb WHERE kunci = 'akun_buka_dasar_detik'$$, '23514', 'D3.4: akun_buka_dasar_detik ends at 3600');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '29'::jsonb WHERE kunci = 'akun_buka_auth_detik'$$, '23514', 'D3.4: akun_buka_auth_detik starts at 30');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '86401'::jsonb WHERE kunci = 'akun_buka_auth_detik'$$, '23514', 'D3.4: akun_buka_auth_detik ends at 86400');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '59'::jsonb WHERE kunci = 'akun_buka_maks_detik'$$, '23514', 'D3.4: akun_buka_maks_detik starts at 60');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '86401'::jsonb WHERE kunci = 'akun_buka_maks_detik'$$, '23514', 'D3.4: akun_buka_maks_detik ends at 86400');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '"30"'::jsonb WHERE kunci = 'akun_buka_dasar_detik'$$, '23514', 'D3.4: a setting is a number, not a string');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '30.5'::jsonb WHERE kunci = 'akun_buka_dasar_detik'$$, '23514', 'D3.4: a setting is a whole number');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '-30'::jsonb WHERE kunci = 'akun_buka_dasar_detik'$$, '23514', 'D3.4: a setting is not negative');
SELECT t.gagal($$INSERT INTO konfigurasi_platform (kunci, nilai) VALUES ('akun_tidak_dikenal', '1'::jsonb)$$, '23514', 'D3.4: an unknown akun_ key is refused (closed set)');
SELECT t.jalan($$INSERT INTO konfigurasi_platform (kunci, nilai) VALUES ('kunci_lain_bebas', '"apa saja"'::jsonb)$$, 'D3.4: other keys still pass through unchecked');
ROLLBACK;
