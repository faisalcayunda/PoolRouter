-- Second pass of the archive delete (20261124): rows the data balikan rule held back at the first pass are released once
-- they stop being held, and the FK data_balikan_item.kode_transaksi that blocked it is a write-time check now.
-- Synthetic data only (NIK prefix 00). Run after 62_f1_arsip_dilindungi.sql. One transaction; nothing is committed.
--
-- Fixture: one provider-day 120 days back with three completed rows A, B, C of three done requests, a verified manifest, the
-- provider with data balikan ON, no accepted batch. So the first pass (fn_arsip_hapus_online) deletes nothing and leaves
-- jumlah_dikecualikan_h02 = 3. B has no item; C has an item in a batch that is still `disusun`.
\set ON_ERROR_STOP on

BEGIN;
CREATE TEMP TABLE _u AS SELECT ((now() AT TIME ZONE 'Asia/Jakarta')::date - 120) AS tgl,
  (((now() AT TIME ZONE 'Asia/Jakarta')::date - 120)::timestamp + interval '10 hours') AT TIME ZONE 'Asia/Jakarta' AS waktu;
-- n = 1, 2, 3 are A, B, C; n = 4 is D (archived, newer than the manifest range), n = 5 is E (not archived: a late row)
CREATE TEMP TABLE _l AS SELECT n, gen_random_uuid() AS rid,
  CASE WHEN n = 4 THEN 'ffffffff-ffff-7fff-8fff-ffffffffff04'::uuid ELSE gen_random_uuid() END AS kode FROM generate_series(1, 5) n;
GRANT SELECT ON _u, _l TO PUBLIC;
UPDATE provider SET data_balikan_aktif = true WHERE provider_id = '20000000-0000-7000-8000-000000000001';

SELECT t.buat_request(jsonb_build_object('request_id', rid, 'status', 'in_flight', 'attempt_count', 1,
  'upstream_pool_id', '30000000-0000-7000-8000-000000000001', 'received_at', (SELECT waktu FROM _u))) FROM _l;
INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id, downstream_endpoint_id,
  provider_config_version, endpoint_config_version, nik, requested_at, status_akses, log_mode, worker_id)
SELECT kode, rid, 1, '20000000-0000-7000-8000-000000000001', '30000000-0000-7000-8000-000000000001', '10000000-0000-7000-8000-000000000001',
       '50000000-0000-7000-8000-000000000001', 1, 1, '00000000000000' || (50 + n), waktu, 'berhasil', 'metadata_only', 'w1' FROM _l, _u;
UPDATE request r SET status = 'done', completed_at = (SELECT waktu FROM _u) + interval '1 minute', final_kode_transaksi = _l.kode,
       sumber_hasil = 'provider', webhook_status = 'terkirim', output_payload = '{"a":{"status":"sesuai"}}'::jsonb FROM _l WHERE r.request_id = _l.rid;
INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor) SELECT rid, 2, 'in_flight', 'done', 'worker' FROM _l;
-- C: an item in a batch that is not accepted. A: its batch is created later (the accepted one), so A starts without an item.
INSERT INTO data_balikan_batch (batch_id, provider_id, pemicu, periode_mulai_at, periode_selesai_at, jumlah_item, status, jadwal_kirim_at, payload_hash, config_ref_version)
  VALUES ('c0000000-0000-7000-8000-0000000000a1', '20000000-0000-7000-8000-000000000001', 'periode', now(), now(), 1, 'disusun', now(), repeat('b', 64), 1);
INSERT INTO data_balikan_item SELECT 'c0000000-0000-7000-8000-0000000000a1', rid, kode, '0000000000000053', '{}', '{}', waktu FROM _l, _u WHERE n = 3;

-- the unit: A, B, C are the object (the only rows marked archived at the first pass); D and E are marked or not later (see below)
INSERT INTO arsip_manifest (manifest_id, tabel_sumber, provider_id, tanggal_wib, objek_kunci, format, versi_contract, jumlah_baris,
    kode_transaksi_min, kode_transaksi_maks, sha256, ukuran_byte, kunci_hmac_versi, nik_mode, payload_mode, nik_kek_id, enkripsi_format_versi,
    dek_terbungkus, status, ditulis_at, diverifikasi_at)
  SELECT 'f6000000-0000-7000-8000-0000000000a1', 'transaction_log', '20000000-0000-7000-8000-000000000001', tgl, 'arsip/transaction_log/a1.parquet',
         'parquet-zstd-1', 'v0.9.5', 3, (SELECT kode FROM _l WHERE n <= 3 ORDER BY kode LIMIT 1), (SELECT kode FROM _l WHERE n <= 3 ORDER BY kode DESC LIMIT 1), repeat('a', 64), 100, 1,
         'enkripsi_aplikasi', 'enkripsi_aplikasi', 'kek-arsip-1', 1, '\xdeadbeef', 'terverifikasi', now(), now() FROM _u;
UPDATE transaction_log SET archived_at = now() WHERE kode_transaksi IN (SELECT kode FROM _l WHERE n <= 3);
SET CONSTRAINTS ALL IMMEDIATE;
SET CONSTRAINTS ALL DEFERRED;

-- ---- the first pass leaves all three online (H-02 holds every row of an active provider without an accepted batch)
SELECT t.ok(fn_arsip_hapus_online('f6000000-0000-7000-8000-0000000000a1') = 0, 'fixture: the first pass deletes nothing, H-02 holds all three rows');
SELECT t.ok((SELECT status = 'online_dihapus' AND jumlah_dikecualikan_h02 = 3 FROM arsip_manifest WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000a1'),
  'fixture: the unit is online_dihapus with three rows left behind');

-- D: archived, in the day, but newer than the last kode of the manifest; its request is accepted, so only the range keeps it.
-- E: completed, in the day, never archived (a late row); its request is accepted too, so only the missing archived_at keeps it.
INSERT INTO data_balikan_batch (batch_id, provider_id, pemicu, periode_mulai_at, periode_selesai_at, jumlah_item, status, jadwal_kirim_at, payload_hash, config_ref_version)
  VALUES ('c0000000-0000-7000-8000-0000000000a2', '20000000-0000-7000-8000-000000000001', 'periode', now(), now(), 2, 'diterima', now(), repeat('c', 64), 1);
INSERT INTO data_balikan_item SELECT 'c0000000-0000-7000-8000-0000000000a2', rid, kode, '0000000000000054', '{}', '{}', waktu FROM _l, _u WHERE n = 4;
INSERT INTO data_balikan_item SELECT 'c0000000-0000-7000-8000-0000000000a2', rid, kode, '0000000000000055', '{}', '{}', waktu FROM _l, _u WHERE n = 5;
UPDATE transaction_log SET archived_at = now() WHERE kode_transaksi IN (SELECT kode FROM _l WHERE n = 4);
SELECT t.ok(t.hitung($q$SELECT count(*) FROM transaction_log l JOIN _l ON _l.kode = l.kode_transaksi WHERE _l.n >= 4$q$) = 2, 'fixture: D and E are online');
-- the item checks of a transaction run at COMMIT in production; flush them now, before any row is released
SET CONSTRAINTS ALL IMMEDIATE;
SET CONSTRAINTS ALL DEFERRED;

-- ---- the FK is gone: an item is checked at write time instead
SELECT t.ok(t.hitung($q$SELECT count(*) FROM pg_constraint WHERE conrelid = 'data_balikan_item'::regclass AND contype = 'f' AND confrelid = 'transaction_log'::regclass$q$) = 0,
  'data_balikan_item no longer has an FK to transaction_log');
SAVEPOINT s_item;
INSERT INTO data_balikan_item (batch_id, request_id, kode_transaksi, nik, field_input, field_metadata, requested_at)
  SELECT 'c0000000-0000-7000-8000-0000000000a1', rid, gen_random_uuid(), '0000000000000052', '{}', '{}', waktu FROM _l, _u WHERE n = 2;
SELECT t.gagal($$SET CONSTRAINTS ALL IMMEDIATE$$, '23503', 'an item that names no log row is refused at write time');
ROLLBACK TO SAVEPOINT s_item;
SET CONSTRAINTS ALL DEFERRED;

-- ---- who may call what
SELECT t.jalan($$SELECT * FROM fn_arsip_lepas_kandidat()$$, 'pr_controller may list the candidates');

-- ---- what the function refuses
SELECT t.gagal($$SELECT fn_arsip_lepas_ditahan(gen_random_uuid())$$, '23514', 'unknown manifest');
SAVEPOINT s_status;
-- a unit that is not finished (no first pass yet) is not released: the first pass owns it
ALTER TABLE arsip_manifest DISABLE TRIGGER arsip_manifest_beku;
UPDATE arsip_manifest SET status = 'terverifikasi', online_dihapus_at = NULL WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000a1';
ALTER TABLE arsip_manifest ENABLE TRIGGER arsip_manifest_beku;
SELECT t.gagal($$SELECT fn_arsip_lepas_ditahan('f6000000-0000-7000-8000-0000000000a1')$$, '23514', 'a manifest that is not online_dihapus is refused');
ROLLBACK TO SAVEPOINT s_status;
SAVEPOINT s_objek;
-- the object is gone (bucket lifecycle): the rows still online are the only copy then, so nothing is released
UPDATE arsip_manifest SET status = 'objek_dihapus', objek_dihapus_at = now() WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000a1';
SELECT t.gagal($$SELECT fn_arsip_lepas_ditahan('f6000000-0000-7000-8000-0000000000a1')$$, '23514', 'objek_dihapus: the online rows are the last copy, nothing is released');
ROLLBACK TO SAVEPOINT s_objek;
SAVEPOINT s_jendela;
SELECT fn_arsip_ubah_retensi('00000000-0000-7000-8000-000000000001', 200, 'jendela lebih panjang untuk uji');
SELECT t.gagal($$SELECT fn_arsip_lepas_ditahan('f6000000-0000-7000-8000-0000000000a1')$$, '23514', 'a unit inside the online window is never released (recomputed inside)');
ROLLBACK TO SAVEPOINT s_jendela;

-- ---- still held: nothing happens, and nothing is a candidate
SELECT t.ok(t.hitung($q$SELECT count(*) FROM fn_arsip_lepas_kandidat()$q$) = 0, 'no candidate while H-02 holds every row');
SELECT t.ok(fn_arsip_lepas_ditahan('f6000000-0000-7000-8000-0000000000a1') = 0, 'held rows stay: nothing released while no batch is accepted');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM transaction_log l JOIN _l ON _l.kode = l.kode_transaksi$q$) = 5, 'all five rows are still online');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM arsip_lepas_catatan$q$) = 0, 'nothing released, nothing in the ledger');

-- ---- A's batch is accepted (a new item for A in an accepted batch): A is no longer held, but P-03 has not purged it yet
SAVEPOINT s_diterima;
INSERT INTO data_balikan_batch (batch_id, provider_id, pemicu, periode_mulai_at, periode_selesai_at, jumlah_item, status, jadwal_kirim_at, payload_hash, config_ref_version)
  VALUES ('c0000000-0000-7000-8000-0000000000a3', '20000000-0000-7000-8000-000000000001', 'periode', now(), now(), 1, 'diterima', now(), repeat('d', 64), 1);
INSERT INTO data_balikan_item SELECT 'c0000000-0000-7000-8000-0000000000a3', rid, kode, '0000000000000051', '{}', '{}', waktu FROM _l, _u WHERE n = 1;
SET CONSTRAINTS ALL IMMEDIATE;
SET CONSTRAINTS ALL DEFERRED;
SELECT t.ok((SELECT NOT fn_ditahan_data_balikan(rid) FROM _l WHERE n = 1) AND (SELECT fn_ditahan_data_balikan(rid) FROM _l WHERE n = 2) AND (SELECT fn_ditahan_data_balikan(rid) FROM _l WHERE n = 3),
  'fixture: A is accepted, B and C are still held');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM fn_arsip_lepas_kandidat()$q$) = 0, 'a row whose request P-03 has not purged yet is not a candidate (the purge joins the log row)');
SELECT t.ok(fn_arsip_lepas_ditahan('f6000000-0000-7000-8000-0000000000a1') = 0, 'A waits for fn_purge_p03: releasing it first would leave its payloads for ever');

-- P-03 purges A (metadata_only log, its TTL long past); B and C are held and skipped by the purge
SELECT t.ok(fn_purge_p03() >= 1, 'fixture: fn_purge_p03 purges A');
SELECT t.ok((SELECT output_purged_at IS NOT NULL FROM request r JOIN _l ON _l.rid = r.request_id WHERE _l.n = 1)
        AND (SELECT output_purged_at IS NULL FROM request r JOIN _l ON _l.rid = r.request_id WHERE _l.n IN (2, 3) LIMIT 1), 'fixture: A purged, the held ones are not');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM fn_arsip_lepas_kandidat()$q$) = 1, 'the unit is a candidate now');
SELECT t.ok((SELECT provider_id = '20000000-0000-7000-8000-000000000001' FROM fn_arsip_lepas_kandidat()), 'the candidate names the provider, so the controller can publish it');
SELECT t.ok(fn_arsip_lepas_ditahan('f6000000-0000-7000-8000-0000000000a1') = 1, 'only A is released');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM transaction_log l JOIN _l ON _l.kode = l.kode_transaksi WHERE _l.n = 1$q$) = 0, 'A is gone from the online table');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM transaction_log l JOIN _l ON _l.kode = l.kode_transaksi WHERE _l.n IN (2, 3)$q$) = 2, 'B and C are still held, and online');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM transaction_log l JOIN _l ON _l.kode = l.kode_transaksi WHERE _l.n = 4$q$) = 1, 'D (archived, outside the range of the manifest) is untouched');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM transaction_log l JOIN _l ON _l.kode = l.kode_transaksi WHERE _l.n = 5$q$) = 1, 'E (no archived_at) is untouched');
SELECT t.ok((SELECT count(*) = 1 AND sum(jumlah) = 1 AND bool_and(dilepas_at IS NOT NULL) FROM arsip_lepas_catatan WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000a1'),
  'the ledger records how many were released');
SELECT t.ok((SELECT status = 'online_dihapus' AND jumlah_dikecualikan_h02 = 3 FROM arsip_manifest WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000a1'),
  'the finished manifest is not touched (frozen): the ledger carries the count');
SELECT t.ok(coalesce(current_setting('poolrouter.arsip_hapus', true), '') <> 'ya', 'the permission to delete ends with the function');
SELECT t.ok(fn_arsip_lepas_ditahan('f6000000-0000-7000-8000-0000000000a1') = 0, 'a second run releases nothing (idempotent)');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM arsip_lepas_catatan$q$) = 1, 'a run that releases nothing writes no ledger row');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM fn_arsip_lepas_kandidat()$q$) = 0, 'no candidate left while B and C stay held');

-- what the rest of the system does when the log row of an accepted item is gone
-- (a) fn_purge_p03 inner-joins the log row, so a request whose row is gone simply drops out: no error, nothing purged
SELECT t.jalan($$SELECT fn_purge_p03()$$, 'fn_purge_p03 runs without error after A left the log table');
-- (b) the composer (penyusun.rs Q4, Q5) joins request to its log row: a request whose row is gone has no row in the result and
-- the query does not fail. A has its item (so the marker in production); the join is what matters, shown here without the marker.
SELECT t.ok(t.hitung($q$SELECT count(*) FROM request r JOIN transaction_log l ON l.kode_transaksi = r.final_kode_transaksi
   WHERE r.status = 'done' AND NOT r.data_balikan_tersusun AND r.request_id = (SELECT rid FROM _l WHERE n = 1)$q$) = 0,
  'the composer join drops A (log row gone) without an error');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM request r JOIN transaction_log l ON l.kode_transaksi = r.final_kode_transaksi
   WHERE r.status = 'done' AND NOT r.data_balikan_tersusun AND r.request_id = (SELECT rid FROM _l WHERE n = 2)$q$) = 1,
  'the same join still returns B, whose row is online');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM data_balikan_item i JOIN _l ON _l.rid = i.request_id WHERE _l.n = 1$q$) = 1, 'the accepted item of A keeps its copy of the data (nik, input, metadata); only the pointer dangles');
SET CONSTRAINTS ALL IMMEDIATE;
SELECT t.jalan($$SET CONSTRAINTS ALL DEFERRED$$, 'nothing dangles that a constraint still guards at commit time');
ROLLBACK TO SAVEPOINT s_diterima;

-- ---- the provider is switched off: B is no longer held, C still is (its item is in a live batch)
SAVEPOINT s_mati;
UPDATE provider SET data_balikan_aktif = false WHERE provider_id = '20000000-0000-7000-8000-000000000001';
SELECT t.ok((SELECT NOT fn_ditahan_data_balikan(rid) FROM _l WHERE n = 2), 'fixture: B is not held now');
SELECT fn_purge_p03();
SELECT t.ok(fn_arsip_lepas_ditahan('f6000000-0000-7000-8000-0000000000a1') = 2, 'A and B are released, C stays (its item is in a batch that is not accepted)');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM transaction_log l JOIN _l ON _l.kode = l.kode_transaksi WHERE _l.n IN (3, 4, 5)$q$) = 3, 'C, D and E stay');
-- the ledger can never account for more than the first pass left behind
SELECT t.ok((SELECT sum(jumlah) FROM arsip_lepas_catatan WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000a1') = 2, 'the ledger says two');
ROLLBACK TO SAVEPOINT s_mati;

-- ---- the first pass leaves a row whose request P-03 has not purged yet: its request still holds the payloads (NIK) and P-03
-- reaches them through the log row. F: done request, accepted item (so not held), metadata_only log, output not purged, own unit.
SAVEPOINT s_pertama;
CREATE TEMP TABLE _f AS SELECT gen_random_uuid() AS rid, gen_random_uuid() AS kode,
  (SELECT waktu - interval '1 day' FROM _u) AS waktu, (SELECT tgl - 1 FROM _u) AS tgl;
GRANT SELECT ON _f TO PUBLIC;
SELECT t.buat_request(jsonb_build_object('request_id', rid, 'status', 'in_flight', 'attempt_count', 1,
  'upstream_pool_id', '30000000-0000-7000-8000-000000000001', 'received_at', waktu)) FROM _f;
INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id, downstream_endpoint_id,
  provider_config_version, endpoint_config_version, nik, requested_at, status_akses, log_mode, worker_id)
SELECT kode, rid, 1, '20000000-0000-7000-8000-000000000001', '30000000-0000-7000-8000-000000000001', '10000000-0000-7000-8000-000000000001',
       '50000000-0000-7000-8000-000000000001', 1, 1, '0000000000000066', waktu, 'berhasil', 'metadata_only', 'w1' FROM _f;
UPDATE request r SET status = 'done', completed_at = _f.waktu + interval '1 minute', final_kode_transaksi = _f.kode,
       sumber_hasil = 'provider', webhook_status = 'terkirim', output_payload = '{"a":{"status":"sesuai"}}'::jsonb FROM _f WHERE r.request_id = _f.rid;
INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor) SELECT rid, 2, 'in_flight', 'done', 'worker' FROM _f;
INSERT INTO data_balikan_batch (batch_id, provider_id, pemicu, periode_mulai_at, periode_selesai_at, jumlah_item, status, jadwal_kirim_at, payload_hash, config_ref_version)
  VALUES ('c0000000-0000-7000-8000-0000000000a4', '20000000-0000-7000-8000-000000000001', 'periode', now(), now(), 1, 'diterima', now(), repeat('e', 64), 1);
-- The item check is a real lock: it takes FOR KEY SHARE on the log row it points at, like the FK it replaced, so a concurrent
-- release delete (FOR UPDATE on the row) waits for the item's transaction instead of racing it. A row lock shows as a non-zero
-- xmax; F is a fresh row, so before the check runs there is none. (A row that was updated, like A to E above, carries one anyway.)
SELECT t.ok((SELECT l.xmax::text::bigint = 0 FROM transaction_log l JOIN _f ON _f.kode = l.kode_transaksi), 'fixture: nothing has locked the log row of F yet');
INSERT INTO data_balikan_item SELECT 'c0000000-0000-7000-8000-0000000000a4', rid, kode, '0000000000000066', '{}', '{}', waktu FROM _f;
SET CONSTRAINTS ALL IMMEDIATE;
SET CONSTRAINTS ALL DEFERRED;
SELECT t.ok((SELECT l.xmax::text::bigint <> 0 FROM transaction_log l JOIN _f ON _f.kode = l.kode_transaksi), 'the item check locks the log row it points at (FOR KEY SHARE), like the FK did');
INSERT INTO arsip_manifest (manifest_id, tabel_sumber, provider_id, tanggal_wib, objek_kunci, format, versi_contract, jumlah_baris,
    kode_transaksi_min, kode_transaksi_maks, sha256, ukuran_byte, kunci_hmac_versi, nik_mode, payload_mode, nik_kek_id, enkripsi_format_versi,
    dek_terbungkus, status, ditulis_at, diverifikasi_at)
  SELECT 'f6000000-0000-7000-8000-0000000000a2', 'transaction_log', '20000000-0000-7000-8000-000000000001', tgl, 'arsip/transaction_log/a2.parquet',
         'parquet-zstd-1', 'v0.9.5', 1, kode, kode, repeat('f', 64), 100, 1,
         'enkripsi_aplikasi', 'enkripsi_aplikasi', 'kek-arsip-1', 1, '\xdeadbeef', 'terverifikasi', now(), now() FROM _f;
UPDATE transaction_log SET archived_at = now() WHERE kode_transaksi = (SELECT kode FROM _f);
SET CONSTRAINTS ALL IMMEDIATE;
SET CONSTRAINTS ALL DEFERRED;
SELECT t.ok((SELECT NOT fn_ditahan_data_balikan(rid) AND NOT fn_arsip_baris_ditahan(rid, kode) AND fn_arsip_menunggu_purge(rid, kode) FROM _f),
  'fixture: F is accepted (not held) but its request is not purged yet');
SELECT t.ok(fn_arsip_hapus_online('f6000000-0000-7000-8000-0000000000a2') = 0, 'the first pass leaves F online while P-03 has not purged its request');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM transaction_log l JOIN _f ON _f.kode = l.kode_transaksi$q$) = 1, 'F is still online after the first pass');
SELECT t.ok((SELECT status = 'online_dihapus' AND jumlah_dikecualikan_h02 = 1 FROM arsip_manifest WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000a2'),
  'the unit is online_dihapus with F counted as left behind (the cap balances)');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM fn_arsip_lepas_kandidat() WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000a2'$q$) = 0, 'F waits for the purge: not a candidate yet');
SELECT t.ok(fn_purge_p03() >= 1, 'fixture: fn_purge_p03 purges the request of F (the log row is still there to join)');
SELECT t.ok((SELECT r.output_purged_at IS NOT NULL AND r.output_payload IS NULL FROM request r JOIN _f ON _f.rid = r.request_id), 'the payload of F is gone: nothing is left behind by the NIK');
SELECT t.ok(fn_arsip_lepas_ditahan('f6000000-0000-7000-8000-0000000000a2') = 1, 'the release pass takes F once it is purged');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM transaction_log l JOIN _f ON _f.kode = l.kode_transaksi$q$) = 0, 'F is gone from the online table');
SELECT t.ok((SELECT sum(jumlah) = 1 FROM arsip_lepas_catatan WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000a2'), 'the ledger balances against jumlah_dikecualikan_h02');
ROLLBACK TO SAVEPOINT s_pertama;

-- ---- the cap: a row nobody counted at the first pass is never released (an extra archived row inside the range)
SAVEPOINT s_tutup;
UPDATE provider SET data_balikan_aktif = false WHERE provider_id = '20000000-0000-7000-8000-000000000001';
SELECT fn_purge_p03();
-- as if only one row had been left behind (a finished manifest is frozen, so the trigger is off for this one statement)
ALTER TABLE arsip_manifest DISABLE TRIGGER arsip_manifest_beku;
UPDATE arsip_manifest SET jumlah_dikecualikan_h02 = 1 WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000a1';
ALTER TABLE arsip_manifest ENABLE TRIGGER arsip_manifest_beku;
SELECT t.gagal($$SELECT fn_arsip_lepas_ditahan('f6000000-0000-7000-8000-0000000000a1')$$, '23514', 'releasing more rows than the first pass left behind is refused and rolled back');
ROLLBACK TO SAVEPOINT s_tutup;

ROLLBACK;
