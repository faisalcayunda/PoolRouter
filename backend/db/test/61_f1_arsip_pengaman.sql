-- BE-4 review fixes: the cap of active restores per auditor (S7), the expiry listing the controller uses (S7) and the NIK key
-- fingerprint (S5). Synthetic data only. Run after 60_f1_roles.sql. Every block is rolled back.
\set ON_ERROR_STOP on

-- ============ B3 and N6: the indexes the delete and the archive queries rely on exist, valid (each is a `-- no-transaction` migration)
SELECT t.ok((SELECT count(*) FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid
              WHERE i.indisvalid AND i.indisready AND c.relname IN ('data_balikan_item_kode_transaksi_idx', 'transaction_log_arsip_tertunda_idx', 'transaction_log_provider_requested_idx')) = 3,
  'B3/N6: the three archive indexes exist and are valid');
SELECT t.ok((SELECT indexdef LIKE '%(kode_transaksi)%' FROM pg_indexes WHERE indexname = 'data_balikan_item_kode_transaksi_idx'),
  'B3: data_balikan_item is indexed by kode_transaksi, the column the FK from transaction_log deletes look up');
SELECT t.ok((SELECT indexdef LIKE '%(provider_id, requested_at)%' AND indexdef LIKE '%archived_at IS NULL%' AND indexdef LIKE '%status_akses IS NOT NULL%'
               FROM pg_indexes WHERE indexname = 'transaction_log_arsip_tertunda_idx'),
  'N6: the backlog index is partial (archived_at IS NULL AND status_akses IS NOT NULL)');

-- ============ S7: at most restore_aktif_maks_per_auditor (5) requests that are antre, berjalan or siap
BEGIN;
INSERT INTO admin_user (pengguna_id, username, password_hash) VALUES
  ('00000000-0000-7000-8000-0000000000b8', 'auditor-batas', '$argon2id$synthetic'),
  ('00000000-0000-7000-8000-0000000000b9', 'auditor-lain', '$argon2id$synthetic');
INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, disetujui_oleh) VALUES
  ('00000000-0000-7000-8000-0000000000b8', 'auditor', '00000000-0000-7000-8000-000000000001', '00000000-0000-7000-8000-000000000002'),
  ('00000000-0000-7000-8000-0000000000b9', 'auditor', '00000000-0000-7000-8000-000000000001', '00000000-0000-7000-8000-000000000002');
CREATE TEMP TABLE _b (n integer PRIMARY KEY, restore_id uuid DEFAULT gen_random_uuid());
INSERT INTO _b SELECT n FROM generate_series(1, 6) n;
GRANT SELECT ON _b TO PUBLIC;
INSERT INTO arsip_restore_permintaan (restore_id, diminta_oleh, audit_id, provider_id, rentang_mulai, rentang_selesai, alasan, status)
  SELECT restore_id, '00000000-0000-7000-8000-0000000000b8', gen_random_uuid(), '20000000-0000-7000-8000-000000000001', '2026-01-01', '2026-01-02', 'uji batas aktif', 'antre'
    FROM _b WHERE n <= 5;
SELECT t.gagal($$INSERT INTO arsip_restore_permintaan (restore_id, diminta_oleh, audit_id, provider_id, rentang_mulai, rentang_selesai, alasan, status)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-0000000000b8', gen_random_uuid(), '20000000-0000-7000-8000-000000000001', '2026-01-01', '2026-01-02', 'uji batas aktif', 'antre')$$,
  '54000', 'S7: the sixth active restore of one auditor is refused (program_limit_exceeded)');
-- another auditor is not affected
SELECT t.jalan($$INSERT INTO arsip_restore_permintaan (restore_id, diminta_oleh, audit_id, provider_id, rentang_mulai, rentang_selesai, alasan, status)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-0000000000b9', gen_random_uuid(), '20000000-0000-7000-8000-000000000001', '2026-01-01', '2026-01-02', 'uji batas aktif', 'antre')$$,
  'S7: the cap is per auditor');
-- a finished request frees a slot: gagal and kedaluwarsa do not count
UPDATE arsip_restore_permintaan SET status = 'gagal', error_terakhir = 'basis_data' WHERE restore_id = (SELECT restore_id FROM _b WHERE n = 1);
SELECT t.jalan($$INSERT INTO arsip_restore_permintaan (restore_id, diminta_oleh, audit_id, provider_id, rentang_mulai, rentang_selesai, alasan, status)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-0000000000b8', gen_random_uuid(), '20000000-0000-7000-8000-000000000001', '2026-01-01', '2026-01-02', 'uji batas aktif', 'antre')$$,
  'S7: a failed request does not count against the cap');
SELECT t.gagal($$INSERT INTO arsip_restore_permintaan (restore_id, diminta_oleh, audit_id, provider_id, rentang_mulai, rentang_selesai, alasan, status)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-0000000000b8', gen_random_uuid(), '20000000-0000-7000-8000-000000000001', '2026-01-01', '2026-01-02', 'uji batas aktif', 'antre')$$,
  '54000', 'S7: the freed slot is taken, the cap holds again');
-- the cap is a platform setting
INSERT INTO konfigurasi_platform (kunci, nilai) VALUES ('restore_aktif_maks_per_auditor', '7'::jsonb);
SELECT t.jalan($$INSERT INTO arsip_restore_permintaan (restore_id, diminta_oleh, audit_id, provider_id, rentang_mulai, rentang_selesai, alasan, status)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-0000000000b8', gen_random_uuid(), '20000000-0000-7000-8000-000000000001', '2026-01-01', '2026-01-02', 'uji batas aktif', 'antre')$$,
  'S7: raising restore_aktif_maks_per_auditor raises the cap');
ROLLBACK;

-- ============ S7: the controller expires restores without the restore worker
BEGIN;
INSERT INTO admin_user (pengguna_id, username, password_hash) VALUES ('00000000-0000-7000-8000-0000000000b7', 'auditor-kedaluwarsa', '$argon2id$synthetic');
INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, disetujui_oleh)
  VALUES ('00000000-0000-7000-8000-0000000000b7', 'auditor', '00000000-0000-7000-8000-000000000001', '00000000-0000-7000-8000-000000000002');
CREATE TEMP TABLE _k (n integer PRIMARY KEY, restore_id uuid DEFAULT gen_random_uuid(), audit_id uuid DEFAULT gen_random_uuid(), status text, diminta interval, sisa interval);
GRANT SELECT ON _k TO PUBLIC;
INSERT INTO _k (n, status, diminta, sisa) VALUES
  (1, 'siap', interval '15 days', interval '-1 hour'),      -- ready and past its expiry: due
  (2, 'siap', interval '1 day', interval '13 days'),        -- ready and valid: not due
  (3, 'gagal', interval '15 days', NULL),                   -- failed, older than 14 days: due
  (4, 'gagal', interval '1 day', NULL),                     -- failed, recent: not due
  (5, 'antre', interval '20 days', NULL);                   -- waiting: never due here
INSERT INTO arsip_restore_permintaan (restore_id, diminta_oleh, audit_id, provider_id, rentang_mulai, rentang_selesai, alasan, status, diminta_at, mulai_at, siap_at, kedaluwarsa_at, jumlah_baris_pulih, error_terakhir)
  SELECT restore_id, '00000000-0000-7000-8000-0000000000b7', audit_id, '20000000-0000-7000-8000-000000000001', '2026-01-01', '2026-01-02', 'uji kedaluwarsa', status, now() - diminta,
         CASE WHEN status IN ('siap') THEN now() - diminta END, CASE WHEN status = 'siap' THEN now() - diminta END, CASE WHEN status = 'siap' THEN now() + sisa END,
         CASE WHEN status = 'siap' THEN 1 END, CASE WHEN status = 'gagal' THEN 'basis_data' END FROM _k;
INSERT INTO arsip_pulih.transaction_log (restore_id, kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id, downstream_endpoint_id,
  provider_config_version, endpoint_config_version, nik, requested_at, status_akses, log_mode, worker_id)
  SELECT restore_id, gen_random_uuid(), gen_random_uuid(), 1, '20000000-0000-7000-8000-000000000001', '30000000-0000-7000-8000-000000000001', '10000000-0000-7000-8000-000000000001',
         '50000000-0000-7000-8000-000000000001', 1, 1, '0000000000000081', '2026-01-02 03:00+00', 'berhasil', 'metadata_only', 'w1' FROM _k WHERE n IN (1, 2);
SELECT t.ok((SELECT array_agg(n ORDER BY n) FROM _k WHERE restore_id IN (SELECT fn_arsip_pulih_jatuh_tempo(100))) = ARRAY[1, 3],
  'S7: the controller lists exactly the ready-and-expired and the failed-over-14-days requests');
SELECT t.ok((SELECT count(*) FROM fn_arsip_pulih_jatuh_tempo(0)) = 0, 'S7: the limit is honoured');
SELECT t.ok((SELECT fn_arsip_pulih_kedaluwarsa(restore_id) FROM _k WHERE n = 1) = 1, 'S7: the controller expires a request through the same function as the restore worker (one restored row removed)');
SELECT t.ok((SELECT status = 'kedaluwarsa' FROM arsip_restore_permintaan WHERE restore_id = (SELECT restore_id FROM _k WHERE n = 1)), 'S7: the request is kedaluwarsa afterwards');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM arsip_pulih.transaction_log WHERE restore_id = (SELECT restore_id FROM _k WHERE n = 1)$q$) = 0, 'S7: its restored rows are gone');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM arsip_pulih.transaction_log WHERE restore_id = (SELECT restore_id FROM _k WHERE n = 2)$q$) = 1, 'S7: a valid restore keeps its rows');
ROLLBACK;

-- ============ S5: one fingerprint per NIK key version; a different key is a mismatch
BEGIN;
SELECT t.ok(fn_nik_hmac_sidik_cocok(7, repeat('a', 64)), 'S5: the first process registers the fingerprint of a version and matches');
SELECT t.ok(fn_nik_hmac_sidik_cocok(7, repeat('a', 64)), 'S5: the same key matches on every later start');
SELECT t.ok(NOT fn_nik_hmac_sidik_cocok(7, repeat('b', 64)), 'S5: another key for the same version does not match, and does not replace the stored fingerprint');
SELECT t.ok(fn_nik_hmac_sidik_cocok(7, repeat('a', 64)), 'S5: the stored fingerprint survived the mismatch');
SELECT t.ok(fn_nik_hmac_sidik_cocok(8, repeat('c', 64)), 'S5: a new version registers its own fingerprint');
SELECT t.gagal($$SELECT fn_nik_hmac_sidik_cocok(0, repeat('a', 64))$$, '23514', 'S5: versions start at 1');
SELECT t.gagal($$SELECT fn_nik_hmac_sidik_cocok(9, 'bukan-hex')$$, '23514', 'S5: a fingerprint is 64 lowercase hex characters');
SELECT t.gagal($$UPDATE nik_hmac_kunci_sidik SET sidik = repeat('d', 64) WHERE versi = 7$$, '23000', 'S5: even the owner cannot rewrite a fingerprint');
SELECT t.gagal($$DELETE FROM nik_hmac_kunci_sidik WHERE versi = 7$$, '23000', 'S5: nor delete it');
SELECT t.ok(fn_nik_hmac_sidik_cocok(7, repeat('a', 64)), 'S5: the archive job role checks it too');
ROLLBACK;

-- ============ one fingerprint for the archive KEK, for the whole fleet
BEGIN;
SELECT t.ok(fn_arsip_kek_sidik_cocok('kek-1111111111111111'), 'KEK: the first worker registers the fingerprint and matches');
SELECT t.ok(fn_arsip_kek_sidik_cocok('kek-1111111111111111'), 'KEK: the same key matches on every later start');
SELECT t.ok(NOT fn_arsip_kek_sidik_cocok('kek-2222222222222222'), 'KEK: another key does not match and does not register itself as a second row');
SELECT t.ok(fn_arsip_kek_sidik_cocok('kek-1111111111111111'), 'KEK: the stored fingerprint survived the mismatch');
SELECT t.ok(t.hitung('SELECT count(*) FROM arsip_kek_sidik') = 1, 'KEK: one row for the fleet');
SELECT t.gagal($$UPDATE arsip_kek_sidik SET kek_id = 'kek-3333333333333333'$$, '23000', 'KEK: even the owner cannot rewrite the fingerprint');
SELECT t.gagal($$DELETE FROM arsip_kek_sidik$$, '23000', 'KEK: nor delete it');
SELECT t.gagal($$INSERT INTO arsip_kek_sidik (satu_baris, kek_id) VALUES (false, 'kek-4444444444444444')$$, '23514', 'KEK: the row key is a constant true');
ROLLBACK;
