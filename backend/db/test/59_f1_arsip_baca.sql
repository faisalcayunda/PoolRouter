-- BE-4: the auditor search over online and restored rows, its audit rows, and the keyed HMAC version. Synthetic data only.
-- Run after 57_f1_arsip_hapus.sql. One transaction; nothing is committed.
\set ON_ERROR_STOP on

BEGIN;
-- a second auditor, to prove a restore belongs to the person who asked for it
INSERT INTO admin_user (pengguna_id, username, password_hash) VALUES ('00000000-0000-7000-8000-0000000000a9', 'auditor-dua', '$argon2id$synthetic');
INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, disetujui_oleh)
  VALUES ('00000000-0000-7000-8000-0000000000a9', 'auditor', '00000000-0000-7000-8000-000000000001', '00000000-0000-7000-8000-000000000002');

-- five restore requests for the first auditor and one for the second; rows live in arsip_pulih
CREATE TEMP TABLE _r (n integer PRIMARY KEY, restore_id uuid, audit_id uuid, pengguna uuid, status text, kedaluwarsa interval, filter jsonb);
GRANT SELECT ON _r TO PUBLIC;
INSERT INTO _r VALUES
  (1, 'a0000000-0000-7000-8000-0000000000b1', 'd0000000-0000-7000-8000-0000000000b1', '00000000-0000-7000-8000-000000000003', 'siap', interval '10 days', NULL),
  (2, 'a0000000-0000-7000-8000-0000000000b2', 'd0000000-0000-7000-8000-0000000000b2', '00000000-0000-7000-8000-000000000003', 'siap', interval '10 days',
      jsonb_build_array(jsonb_build_object('versi', 1, 'hmac', repeat('b', 64)))),
  (3, 'a0000000-0000-7000-8000-0000000000b3', 'd0000000-0000-7000-8000-0000000000b3', '00000000-0000-7000-8000-000000000003', 'siap', interval '-1 day', NULL),
  (4, 'a0000000-0000-7000-8000-0000000000b4', 'd0000000-0000-7000-8000-0000000000b4', '00000000-0000-7000-8000-000000000003', 'berjalan', NULL, NULL),
  (5, 'a0000000-0000-7000-8000-0000000000b5', 'd0000000-0000-7000-8000-0000000000b5', '00000000-0000-7000-8000-0000000000a9', 'siap', interval '10 days', NULL);
INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, hasil, sumber_ip, sesi_id, alasan, target_restore_id, sumber, filter_kueri)
  SELECT audit_id, pengguna, 'auditor', 'minta_restore', 'tidak_ada', 'diizinkan', '10.0.0.9', 'sesi-uji', 'pemeriksaan rutin uji', restore_id, 'online', '{}' FROM _r;
INSERT INTO arsip_restore_permintaan (restore_id, diminta_oleh, audit_id, provider_id, rentang_mulai, rentang_selesai, nik_hmac_per_versi, nik_tersamar, alasan, status,
                                      diminta_at, mulai_at, siap_at, kedaluwarsa_at, jumlah_baris_pulih)
  SELECT restore_id, pengguna, audit_id, '20000000-0000-7000-8000-000000000001', '2026-01-01', '2026-01-03', filter, CASE WHEN filter IS NULL THEN NULL ELSE '0043' END,
         'pemeriksaan rutin uji', status, now() - interval '1 hour', CASE WHEN status = 'antre' THEN NULL ELSE now() - interval '50 minutes' END,
         CASE WHEN status = 'siap' THEN now() - interval '40 minutes' END, CASE WHEN status = 'siap' THEN now() + kedaluwarsa END, 1 FROM _r;
-- the same attempt restored by requests 1 and 2 (distinct once in the answer); an attempt restored for another NIK
INSERT INTO arsip_pulih.transaction_log (restore_id, kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id, downstream_endpoint_id,
  provider_config_version, endpoint_config_version, nik, requested_at, status_akses, log_mode, worker_id)
  SELECT r.restore_id, 'b0000000-0000-7000-8000-0000000000c1', 'e0000000-0000-7000-8000-0000000000c1', 1, '20000000-0000-7000-8000-000000000001',
         '30000000-0000-7000-8000-000000000001', '10000000-0000-7000-8000-000000000001', '50000000-0000-7000-8000-000000000001', 1, 1,
         '0000000000000043', '2026-01-02 03:00+00', 'berhasil', 'metadata_only', 'w1' FROM _r r WHERE r.n IN (1, 2, 3, 4, 5);
INSERT INTO arsip_pulih.transaction_log (restore_id, kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id, downstream_endpoint_id,
  provider_config_version, endpoint_config_version, nik, requested_at, status_akses, log_mode, worker_id)
  VALUES ('a0000000-0000-7000-8000-0000000000b1', 'b0000000-0000-7000-8000-0000000000c2', 'e0000000-0000-7000-8000-0000000000c2', 1, '20000000-0000-7000-8000-000000000001',
         '30000000-0000-7000-8000-000000000001', '10000000-0000-7000-8000-000000000001', '50000000-0000-7000-8000-000000000001', 1, 1,
         '0000000000000099', '2026-01-02 04:00+00', 'berhasil', 'metadata_only', 'w1');

-- restore 2 (filter: another HMAC) also holds a row of the same NIK that restore 1 does not: it must not be returned,
-- because no audit row names restore 2 when it is not consulted
INSERT INTO arsip_pulih.transaction_log (restore_id, kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id, downstream_endpoint_id,
  provider_config_version, endpoint_config_version, nik, requested_at, status_akses, log_mode, worker_id)
  VALUES ('a0000000-0000-7000-8000-0000000000b2', 'b0000000-0000-7000-8000-0000000000c3', 'e0000000-0000-7000-8000-0000000000c3', 1, '20000000-0000-7000-8000-000000000001',
         '30000000-0000-7000-8000-000000000001', '10000000-0000-7000-8000-000000000001', '50000000-0000-7000-8000-000000000001', 1, 1,
         '0000000000000043', '2026-01-02 05:00+00', 'berhasil', 'metadata_only', 'w1');

-- ---- the search returns the restored row once, from the caller's own usable restores only
SELECT t.ok((SELECT count(*) = 1 AND bool_and(sumber = 'arsip') FROM fn_auditor_cari_nik('00000000-0000-7000-8000-000000000003', '0000000000000043', repeat('a', 64),
  '2026-01-01Z', '2026-01-05Z', 'investigasi uji', '10.0.0.2', 'sesi-au', 1)), 'the restored attempt comes back once, marked arsip');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM audit_akses WHERE aksi = 'cari_nik' AND sumber = 'online' AND pengguna_id = '00000000-0000-7000-8000-000000000003'
  AND kunci_hmac_versi = 1 AND nik_hmac = repeat('a', 64) AND target_restore_id IS NULL$q$) = 1, 'one online cari_nik row per call, with the key version');
-- request 1 (no filter) is consulted; request 2 holds another NIK (its filter has a different HMAC); 3 is expired, 4 is not ready, 5 is somebody else's
SELECT t.ok(t.hitung($q$SELECT count(*) FROM audit_akses WHERE aksi = 'cari_nik' AND sumber = 'arsip' AND pengguna_id = '00000000-0000-7000-8000-000000000003'
  AND target_restore_id = 'a0000000-0000-7000-8000-0000000000b1' AND jumlah_record = 1 AND kunci_hmac_versi = 1$q$) = 1, 'one archive row for the restore that was consulted');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM audit_akses WHERE aksi = 'cari_nik' AND sumber = 'arsip' AND target_restore_id <> 'a0000000-0000-7000-8000-0000000000b1'$q$) = 0,
  'restores that are another NIK, expired, running or another auditor''s are not consulted');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM audit_akses WHERE aksi = 'cari_nik' AND filter_kueri::text ~ '[0-9]{16}'$q$) = 0, 'no audit row holds a full NIK');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM audit_akses WHERE aksi = 'cari_nik' AND kunci_hmac_versi IS NOT NULL AND filter_kueri ? 'nik_hmac'$q$) = 0,
  'S3: a new cari_nik row keeps the pseudonym in its column only, not again inside filter_kueri');

-- a restore whose filter holds this NIK's HMAC is consulted too (the same NIK searched under the HMAC that restore 2 stored)
SELECT t.ok((SELECT count(*) FROM fn_auditor_cari_nik('00000000-0000-7000-8000-000000000003', '0000000000000043', repeat('b', 64), '2026-01-01Z', '2026-01-05Z',
  'investigasi uji', '10.0.0.2', 'sesi-au', 1)) = 2, 'both restores are consulted now: the shared attempt once, plus the row only restore 2 holds');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM audit_akses WHERE aksi = 'cari_nik' AND sumber = 'arsip' AND target_restore_id = 'a0000000-0000-7000-8000-0000000000b2'$q$) = 1,
  'the second restore is consulted when its filter names this NIK');

-- a row that H-02 kept online is returned once, as online
INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id, downstream_endpoint_id,
  provider_config_version, endpoint_config_version, nik, requested_at, status_akses, log_mode, worker_id)
  SELECT 'b0000000-0000-7000-8000-0000000000c1', request_id, 1, '20000000-0000-7000-8000-000000000001', '30000000-0000-7000-8000-000000000001', '10000000-0000-7000-8000-000000000001',
         '50000000-0000-7000-8000-000000000001', 1, 1, '0000000000000043', '2026-01-02 03:00+00', 'berhasil', 'metadata_only', 'w1'
    FROM (SELECT t.buat_request(jsonb_build_object('status', 'in_flight', 'attempt_count', 1, 'upstream_pool_id', '30000000-0000-7000-8000-000000000001')) AS request_id) x;
SELECT t.ok((SELECT count(*) = 1 AND bool_and(sumber = 'online') FROM fn_auditor_cari_nik('00000000-0000-7000-8000-000000000003', '0000000000000043', repeat('a', 64),
  '2026-01-01Z', '2026-01-05Z', 'investigasi uji', '10.0.0.2', 'sesi-au', 1)), 'a row that is online and restored is returned once, as online');
-- S2: the key version is required. NULL marks a legacy unkeyed digest, so neither a missing nor a NULL version may write a row.
SELECT t.gagal($$SELECT * FROM fn_auditor_cari_nik('00000000-0000-7000-8000-000000000003', '0000000000000043', repeat('c', 64), '2026-01-01Z', '2026-01-05Z', 'US-14', '10.0.0.2', 'sesi-au')$$,
  '42883', 'S2: the call shape without a key version does not exist any more');
SELECT t.gagal($$SELECT * FROM fn_auditor_cari_nik('00000000-0000-7000-8000-000000000003', '0000000000000043', repeat('c', 64), '2026-01-01Z', '2026-01-05Z', 'US-14', '10.0.0.2', 'sesi-au', NULL)$$,
  '22004', 'S2: a NULL key version is refused by the search');
SELECT t.gagal($$SELECT * FROM fn_ekspor_log_auditor('00000000-0000-7000-8000-000000000003', gen_random_uuid(), 'audit rutin', repeat('c', 64), '************0043', '2026-01-01Z', '2026-01-05Z', NULL, '10.0.0.2', 'sesi-au', '0000000000000043', NULL)$$,
  '22004', 'S2: a NULL key version is refused by the export');
SELECT t.gagal($$SELECT * FROM fn_ekspor_log_auditor('00000000-0000-7000-8000-000000000003', gen_random_uuid(), 'audit rutin', repeat('c', 64), '************0043', '2026-01-01Z', '2026-01-05Z', NULL, '10.0.0.2', 'sesi-au')$$,
  '42883', 'S2: the export without p_nik and a key version does not exist any more');
-- the provider of every returned row is part of the answer (the console prefills the archive form from it)
SELECT t.ok((SELECT count(*) = 1 AND bool_and(provider_id = '20000000-0000-7000-8000-000000000001') FROM fn_auditor_cari_nik('00000000-0000-7000-8000-000000000003', '0000000000000043', repeat('a', 64),
  '2026-01-01Z', '2026-01-05Z', 'investigasi uji', '10.0.0.2', 'sesi-au', 1)), 'every row of the search names its provider');
-- the other auditor does not see the rows of a restore the first auditor asked for
SELECT t.ok((SELECT count(*) FROM fn_auditor_cari_nik('00000000-0000-7000-8000-0000000000a9', '0000000000000099', repeat('d', 64), '2026-01-01Z', '2026-01-05Z', 'periksa uji ok', '10.0.0.3', 'sesi-dua', 1)) = 0,
  'the second auditor does not see the first auditor''s restore rows');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM audit_akses WHERE aksi = 'cari_nik' AND nik_hmac = repeat('c', 64) AND kunci_hmac_versi IS NULL$q$) = 0, 'S2: the refused calls wrote no audit row');

-- ---- constraints of the audit table around restore (the conflict of chk_audit_target_restore vs chk_audit_sumber_arsip)
SELECT t.jalan($$INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, hasil, sumber_ip, sesi_id, alasan, filter_kueri, sumber, target_restore_id)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-000000000003', 'auditor', 'cari_nik', 'utuh', 'diizinkan', '10.0.0.1', 's', 'uji ok', '{}', 'arsip', 'a0000000-0000-7000-8000-0000000000b1')$$,
  'cari_nik with sumber = arsip and a restore id is valid now');
SELECT t.gagal($$INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, hasil, sumber_ip, sesi_id, alasan, filter_kueri, sumber, target_restore_id)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-000000000003', 'auditor', 'cari_nik', 'utuh', 'diizinkan', '10.0.0.1', 's', 'uji ok', '{}', 'online', 'a0000000-0000-7000-8000-0000000000b1')$$,
  '23514', 'cari_nik online must not carry a restore id');
SELECT t.gagal($$INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, hasil, sumber_ip, sesi_id, alasan, filter_kueri, sumber)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-000000000003', 'auditor', 'cari_nik', 'utuh', 'diizinkan', '10.0.0.1', 's', 'uji ok', '{}', 'arsip')$$,
  '23514', 'DQ-49 (d): an archive row needs a restore id');
SELECT t.gagal($$INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, hasil, sumber_ip, sesi_id, alasan, filter_kueri, target_restore_id)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-000000000003', 'auditor', 'cari_log', 'tersamar', 'diizinkan', '10.0.0.1', 's', 'uji ok', '{}', 'a0000000-0000-7000-8000-0000000000b1')$$,
  '23514', 'other actions never carry a restore id');
SELECT t.gagal($$INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, hasil, sumber_ip, sesi_id, alasan)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-000000000003', 'auditor', 'minta_restore', 'tidak_ada', 'diizinkan', '10.0.0.1', 's', 'uji ok')$$,
  '23514', 'minta_restore still needs its restore id');

-- ---- the restore worker role: writes restore_arsip, reads the validity of a restore, expires a restore
SELECT t.jalan($$SELECT fn_konfigurasi_int('restore_masa_berlaku_hari', 14)$$, 'pr_restore reads the validity setting');
SELECT t.jalan($$INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, hasil, sumber_ip, sesi_id, alasan, sumber, target_restore_id, filter_kueri)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-000000000003', 'auditor', 'restore_arsip', 'tidak_ada', 'diizinkan', 'internal', 'restore-worker', 'pemeriksaan rutin uji', 'arsip', 'a0000000-0000-7000-8000-0000000000b1', '{}')$$,
  'pr_restore writes the restore_arsip row');
SELECT t.ok(fn_arsip_pulih_kedaluwarsa('a0000000-0000-7000-8000-0000000000b5') = 0, 'an unexpired request is left alone');
UPDATE arsip_restore_permintaan SET kedaluwarsa_at = now() - interval '1 minute', siap_at = now() - interval '2 days', mulai_at = now() - interval '2 days' WHERE restore_id = 'a0000000-0000-7000-8000-0000000000b1';
SELECT t.ok(fn_arsip_pulih_kedaluwarsa('a0000000-0000-7000-8000-0000000000b1') = 2, 'AR-07: expiry removes the restored rows of the request');
SELECT t.ok((SELECT status = 'kedaluwarsa' AND nik_hmac_per_versi IS NULL AND nik_tersamar IS NULL FROM arsip_restore_permintaan WHERE restore_id = 'a0000000-0000-7000-8000-0000000000b1'),
  'AR-07: the request keeps its status but loses its pseudonyms');
ROLLBACK;
