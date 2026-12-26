-- BE-4: online delete of archived transaction_log rows (AR-04), the retention key, and the FK that used to block it.
-- Synthetic data only (NIK prefix 00). Run after 56_f1_arsip_mfa.sql.
\set ON_ERROR_STOP on

-- ============ retention window (Q-02 is an assumption: 90 days, configurable)
BEGIN;
SELECT t.ok(fn_arsip_batas_tanggal() = (now() AT TIME ZONE 'Asia/Jakarta')::date - 90, 'Q-02 [assumption]: the online window is 90 WIB days by default');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '5'::jsonb WHERE kunci = 'retensi_online_hari'$$, '23514', 'retensi_online_hari below 30 refused');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '"90"'::jsonb WHERE kunci = 'retensi_online_hari'$$, '23514', 'retensi_online_hari must be a number');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '99999'::jsonb WHERE kunci = 'retensi_online_hari'$$, '23514', 'retensi_online_hari above 3650 refused');
-- N5: the window changes only through fn_arsip_ubah_retensi, which says who and why; a direct UPDATE is refused even for the owner
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '120'::jsonb WHERE kunci = 'retensi_online_hari'$$, '42501', 'N5: a direct UPDATE of retensi_online_hari is refused');
SELECT t.gagal($$SELECT fn_arsip_ubah_retensi('00000000-0000-7000-8000-000000000003', 120, 'perpanjang jendela online uji')$$, '42501', 'N5: an auditor cannot change the retention');
SELECT t.gagal($$SELECT fn_arsip_ubah_retensi('00000000-0000-7000-8000-000000000001', 120, 'pendek')$$, '23514', 'N5: the reason is mandatory (10 to 500 characters)');
SELECT t.gagal($$SELECT fn_arsip_ubah_retensi('00000000-0000-7000-8000-000000000001', 10, 'jendela terlalu pendek uji')$$, '23514', 'N5: the 30 to 3650 range still applies through the function');
SELECT t.ok(fn_arsip_ubah_retensi('00000000-0000-7000-8000-000000000001', 120, 'perpanjang jendela online uji') = 90, 'N5: the function returns the old value');
SELECT t.ok(fn_arsip_batas_tanggal() = (now() AT TIME ZONE 'Asia/Jakarta')::date - 120, 'the key changes the window');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM audit_konfigurasi WHERE entitas_jenis = 'konfigurasi_platform' AND aksi = 'ubah'
  AND pengguna_id = '00000000-0000-7000-8000-000000000001' AND alasan = 'perpanjang jendela online uji'
  AND nilai_lama = '{"kunci": "retensi_online_hari", "nilai": 90}' AND nilai_baru = '{"kunci": "retensi_online_hari", "nilai": 120}'$q$) = 1,
  'N5: the change is in audit_konfigurasi with who, why, old and new value');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '121'::jsonb WHERE kunci = 'retensi_online_hari'$$, '42501', 'N5: the door closes again after the function');
SELECT t.jalan($$SELECT fn_arsip_ubah_retensi('00000000-0000-7000-8000-000000000001', 90, 'kembalikan jendela online uji')$$, 'N5: pr_admin_api may call the function (a future admin operation)');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '45'::jsonb WHERE kunci = 'retensi_online_hari'$$, '42501', 'N5: pr_admin_api cannot update the row directly either');
ROLLBACK;

-- the controller reads four manifest columns and nothing that would let it open or find an object
SELECT t.jalan('SELECT tabel_sumber, provider_id, tanggal_wib, status FROM arsip_manifest', 'pr_controller reads the four non-personal manifest columns');
SELECT t.jalan('SELECT fn_arsip_batas_tanggal()', 'pr_controller reads the online window');

-- ============ fixtures: one provider-day archived and verified, two done requests, one held by data balikan
BEGIN;   -- one transaction for the whole block; every case below runs in a SAVEPOINT and nothing is committed
CREATE TEMP TABLE _u AS SELECT ((now() AT TIME ZONE 'Asia/Jakarta')::date - 120) AS tgl,
  (((now() AT TIME ZONE 'Asia/Jakarta')::date - 120)::timestamp + interval '10 hours') AT TIME ZONE 'Asia/Jakarta' AS waktu;
CREATE TEMP TABLE _l AS SELECT n, gen_random_uuid() AS kode, gen_random_uuid() AS rid FROM generate_series(1, 3) n;
GRANT SELECT ON _u, _l TO PUBLIC;
-- The fixture provider has data balikan on, which would make H-02 hold every done request of the unit. The base case here is a
-- provider without it: only the item on attempt 3 holds a row. Cases for an active provider switch it back on.
UPDATE provider SET data_balikan_aktif = false WHERE provider_id = '20000000-0000-7000-8000-000000000001';

-- requests first (in flight), then their attempts, then the requests are closed with the final log pointer (the F0 order)
SELECT t.buat_request(jsonb_build_object('request_id', rid, 'status', 'in_flight', 'attempt_count', 1,
  'upstream_pool_id', '30000000-0000-7000-8000-000000000001', 'received_at', (SELECT waktu FROM _u))) FROM _l;
-- three completed attempts of the same provider-day; each belongs to a done request
INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id, downstream_endpoint_id,
  provider_config_version, endpoint_config_version, nik, requested_at, status_akses, log_mode, worker_id)
SELECT kode, rid, 1, '20000000-0000-7000-8000-000000000001', '30000000-0000-7000-8000-000000000001', '10000000-0000-7000-8000-000000000001',
       '50000000-0000-7000-8000-000000000001', 1, 1, '00000000000000' || (40 + n), waktu, 'berhasil', 'metadata_only', 'w1' FROM _l, _u;
UPDATE request r SET status = 'done', completed_at = (SELECT waktu FROM _u) + interval '1 minute', final_kode_transaksi = _l.kode,
       sumber_hasil = 'provider', webhook_status = 'terkirim', output_payload = '{"a":{"status":"sesuai"}}'::jsonb FROM _l WHERE r.request_id = _l.rid;
INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor) SELECT rid, 2, 'in_flight', 'done', 'worker' FROM _l;
-- P-03 has purged the three requests (the provider is inactive here): since 20261125 the first pass leaves a row whose request is
-- not purged yet, so every case below that expects a row to go starts from purged requests. (63 covers the row that waits.)
SELECT t.ok(fn_purge_p03() >= 3, 'fixture: fn_purge_p03 purged the three requests');
-- attempt 3 is held by an unaccepted data balikan batch (H-02)
INSERT INTO data_balikan_batch (batch_id, provider_id, pemicu, periode_mulai_at, periode_selesai_at, jumlah_item, status, jadwal_kirim_at, payload_hash, config_ref_version)
  VALUES ('c0000000-0000-7000-8000-0000000000e1', '20000000-0000-7000-8000-000000000001', 'periode', now(), now(), 1, 'disusun', now(), repeat('b', 64), 1);
INSERT INTO data_balikan_item SELECT 'c0000000-0000-7000-8000-0000000000e1', rid, kode, '0000000000000043', '{}', '{}', waktu FROM _l, _u WHERE n = 3;
-- the manifest of the unit: the object was written and verified, so the rows are marked archived
INSERT INTO arsip_manifest (manifest_id, tabel_sumber, provider_id, tanggal_wib, objek_kunci, format, versi_contract, jumlah_baris,
    kode_transaksi_min, kode_transaksi_maks, sha256, ukuran_byte, kunci_hmac_versi, nik_mode, payload_mode, nik_kek_id, enkripsi_format_versi,
    dek_terbungkus, status, ditulis_at, diverifikasi_at)
  SELECT 'f6000000-0000-7000-8000-0000000000e1', 'transaction_log', '20000000-0000-7000-8000-000000000001', tgl, 'arsip/transaction_log/e1.parquet',
         'parquet-zstd-1', 'v0.9.5', 3, (SELECT kode FROM _l ORDER BY kode LIMIT 1), (SELECT kode FROM _l ORDER BY kode DESC LIMIT 1), repeat('a', 64), 100, 1,
         'enkripsi_aplikasi', 'enkripsi_aplikasi', 'kek-arsip-1', 1, '\xdeadbeef', 'terverifikasi', now(), now() FROM _u;
UPDATE transaction_log SET archived_at = now() WHERE kode_transaksi IN (SELECT kode FROM _l);

-- Flush the deferred checks of the fixture now (they ran at COMMIT in production, in earlier transactions), so the
-- checks forced below belong to the delete only.
SET CONSTRAINTS ALL IMMEDIATE;
SET CONSTRAINTS ALL DEFERRED;

-- ---- red before the migration: the FK request_final_log_fk makes a delete impossible, and nobody holds a delete path
-- direct delete is never possible for the job roles, whatever session variable they set
-- even the table owner cannot delete without the function: the variable is not set
SAVEPOINT s1;
SELECT t.gagal($$DELETE FROM transaction_log WHERE kode_transaksi = (SELECT kode FROM _l ORDER BY kode LIMIT 1)$$, '23000', 'tg_append_only: a plain delete is refused');
ROLLBACK TO SAVEPOINT s1;
-- the variable opens only transaction_log, never another append-only table
SAVEPOINT s2;
SET LOCAL poolrouter.arsip_hapus = 'ya';
SELECT t.gagal($$DELETE FROM audit_akses$$, '23000', 'the session variable does not open audit_akses');
SELECT t.gagal($$DELETE FROM request_status_history$$, '23000', 'the session variable does not open request_status_history');
ROLLBACK TO SAVEPOINT s2;

-- ---- the function refuses what it must refuse
SELECT t.gagal($$SELECT fn_arsip_hapus_online(gen_random_uuid())$$, '23514', 'unknown manifest');
SAVEPOINT s3;
UPDATE arsip_manifest SET status = 'ditulis', diverifikasi_at = NULL WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000e1';
SELECT t.gagal($$SELECT fn_arsip_hapus_online('f6000000-0000-7000-8000-0000000000e1')$$, '23514', 'AR-04: an unverified object never lets rows go');
ROLLBACK TO SAVEPOINT s3;
SAVEPOINT s4;
UPDATE arsip_manifest SET jumlah_baris = 2 WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000e1';
SELECT t.gagal($$SELECT fn_arsip_hapus_online('f6000000-0000-7000-8000-0000000000e1')$$, '23514', 'AR-04: archived rows must equal the manifest row count');
ROLLBACK TO SAVEPOINT s4;
SAVEPOINT s5;
SELECT fn_arsip_ubah_retensi('00000000-0000-7000-8000-000000000001', 200, 'jendela lebih panjang untuk uji');
SELECT t.gagal($$SELECT fn_arsip_hapus_online('f6000000-0000-7000-8000-0000000000e1')$$, '23514', 'AR-04: a unit inside the online window is never deleted (recomputed inside)');
ROLLBACK TO SAVEPOINT s5;
SAVEPOINT s6;
-- rows that are not marked archived are never deleted: unmark one and the counts disagree
UPDATE transaction_log SET archived_at = NULL WHERE kode_transaksi = (SELECT kode FROM _l ORDER BY kode DESC LIMIT 1);
SELECT t.gagal($$SELECT fn_arsip_hapus_online('f6000000-0000-7000-8000-0000000000e1')$$, '23514', 'AR-04: a row without archived_at is not part of the verified object');
ROLLBACK TO SAVEPOINT s6;

-- ---- the delete itself: two rows go, the held row stays, the request rows keep their (now dangling) final pointer
SAVEPOINT s7;
SELECT t.ok(fn_arsip_hapus_online('f6000000-0000-7000-8000-0000000000e1') = 2, 'AR-04: deleted the two rows that are archived and not held');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM transaction_log WHERE kode_transaksi IN (SELECT kode FROM _l)$q$) = 1, 'the row held by data balikan (H-02) stays online');
-- the deferred constraints are checked now, as they would be at COMMIT: the old FK request_final_log_fk fails here (23503)
SELECT t.jalan('SET CONSTRAINTS ALL IMMEDIATE', 'at commit time nothing dangles that a constraint still guards');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM request r JOIN _l ON r.request_id = _l.rid WHERE r.status = 'done' AND r.final_kode_transaksi = _l.kode$q$) = 3,
  'request rows are untouched: terminal state is frozen (T-05) and still points at its final attempt');
SELECT t.ok((SELECT status = 'online_dihapus' AND online_dihapus_at IS NOT NULL AND jumlah_dikecualikan_h02 = 1 FROM arsip_manifest WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000e1'),
  'the manifest moved to online_dihapus in the same transaction, with the held count');
SELECT t.ok(fn_arsip_hapus_online('f6000000-0000-7000-8000-0000000000e1') = 0, 'AR-04: a rerun after online_dihapus is a no-op');
-- the delete left no session variable behind in this transaction
SELECT t.ok(coalesce(current_setting('poolrouter.arsip_hapus', true), '') <> 'ya', 'the permission to delete ends with the function');
SELECT t.gagal($$DELETE FROM transaction_log$$, '23000', 'after the function, a plain delete is refused again');
ROLLBACK TO SAVEPOINT s7;

-- ---- the replacement of the FK keeps the write-time check
SAVEPOINT s9;
SET CONSTRAINTS ALL DEFERRED;   -- a rolled-back SET CONSTRAINTS ALL IMMEDIATE above leaves the mode as it was
SELECT t.buat_request(jsonb_build_object('request_id', 'a0000000-0000-7000-8000-0000000000e9', 'status', 'in_flight', 'attempt_count', 1,
  'upstream_pool_id', '30000000-0000-7000-8000-000000000001'));
UPDATE request SET status = 'failed', failure_reason = 'retry_habis', completed_at = now(), final_kode_transaksi = gen_random_uuid(), webhook_status = 'terkirim'
 WHERE request_id = 'a0000000-0000-7000-8000-0000000000e9';
INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor) VALUES ('a0000000-0000-7000-8000-0000000000e9', 2, 'in_flight', 'failed', 'worker');
SELECT t.gagal($$SET CONSTRAINTS ALL IMMEDIATE$$, '23503', 'a final_kode_transaksi that names no log row is still refused at write time');
ROLLBACK TO SAVEPOINT s9;
ROLLBACK;
