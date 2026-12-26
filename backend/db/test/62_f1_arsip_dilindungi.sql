-- BE-4 data-loss review (B1, B2, N4): what the online delete keeps, and what a finished manifest refuses.
-- Synthetic data only (NIK prefix 00). Run after 61_f1_arsip_pengaman.sql. Same fixture as 57: one provider-day, three done
-- requests, one of them held by an item. One transaction; nothing is committed.
\set ON_ERROR_STOP on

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
-- not purged yet, so a case that expects a row to go needs its request purged first. (63 covers the row that waits.)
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

-- ---- B1: a request that H-02 holds survives the delete even when it has no data_balikan_item yet
-- (provider with data balikan, done request of the provider, no accepted batch): fn_ditahan_data_balikan is the rule
SAVEPOINT s7b;
UPDATE provider SET data_balikan_aktif = true WHERE provider_id = '20000000-0000-7000-8000-000000000001';
SELECT t.ok((SELECT count(*) FROM _l WHERE fn_ditahan_data_balikan(rid)) = 3, 'fixture: all three requests are held by H-02 now (two of them have no item)');
SELECT t.ok(fn_arsip_hapus_online('f6000000-0000-7000-8000-0000000000e1') = 0, 'B1: nothing is deleted while H-02 holds every row, items or not');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM transaction_log WHERE kode_transaksi IN (SELECT kode FROM _l)$q$) = 3, 'B1: the rows of requests without an item are still online');
SELECT t.ok((SELECT status = 'online_dihapus' AND jumlah_dikecualikan_h02 = 3 FROM arsip_manifest WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000e1'),
  'B1: the held rows are counted in jumlah_dikecualikan_h02 (rows of the object minus rows deleted)');
ROLLBACK TO SAVEPOINT s7b;
-- only the accepted request goes: provider active, request 1 is accepted (its item is in a `diterima` batch, which no longer holds the
-- row since 20261124 replaced the FK), 3 has an item in a batch that is not accepted, 2 is held
SAVEPOINT s7c;
UPDATE provider SET data_balikan_aktif = true WHERE provider_id = '20000000-0000-7000-8000-000000000001';
INSERT INTO data_balikan_batch (batch_id, provider_id, pemicu, periode_mulai_at, periode_selesai_at, jumlah_item, status, jadwal_kirim_at, payload_hash, config_ref_version)
  VALUES ('c0000000-0000-7000-8000-0000000000e2', '20000000-0000-7000-8000-000000000001', 'periode', now(), now(), 1, 'diterima', now(), repeat('c', 64), 1);
INSERT INTO data_balikan_item SELECT 'c0000000-0000-7000-8000-0000000000e2', rid, kode, '0000000000000041', '{}', '{}', waktu FROM _l, _u WHERE n = 1;
SELECT t.ok((SELECT NOT fn_ditahan_data_balikan(rid) FROM _l WHERE n = 1), 'fixture: request 1 is accepted, so H-02 no longer holds it');
SELECT t.ok(fn_arsip_hapus_online('f6000000-0000-7000-8000-0000000000e1') = 1,
  'B1: the accepted request goes although its item references the row (the item is a copy; the FK is a write-time check now), the other two are held');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM transaction_log WHERE kode_transaksi IN (SELECT kode FROM _l)$q$) = 2, 'B1: the rows of the two held requests are still online');
ROLLBACK TO SAVEPOINT s7c;

-- ---- N4: the delete stays inside the kode_transaksi range of the manifest
SAVEPOINT s7d;
UPDATE arsip_manifest SET kode_transaksi_maks = (SELECT kode FROM _l ORDER BY kode LIMIT 1) WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000e1';
SELECT t.ok(fn_arsip_hapus_online('f6000000-0000-7000-8000-0000000000e1') = (SELECT count(*) FROM _l WHERE kode = (SELECT kode FROM _l ORDER BY kode LIMIT 1) AND n <> 3),
  'N4: only a row inside [kode_transaksi_min, kode_transaksi_maks] of the manifest can go');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM transaction_log WHERE kode_transaksi IN (SELECT kode FROM _l)$q$) >= 2, 'N4: at least two of the three rows stayed');
ROLLBACK TO SAVEPOINT s7d;

-- ---- B2: a finished manifest is frozen; only objek_dihapus may follow online_dihapus
SAVEPOINT s7e;
SELECT fn_arsip_hapus_online('f6000000-0000-7000-8000-0000000000e1');
SELECT t.gagal($$UPDATE arsip_manifest SET status = 'ditulis', diverifikasi_at = NULL, online_dihapus_at = NULL WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000e1'$$, '23000', 'B2: online_dihapus cannot go back to ditulis');
SELECT t.gagal($$UPDATE arsip_manifest SET status = 'gagal_verifikasi' WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000e1'$$, '23000', 'B2: online_dihapus cannot become gagal_verifikasi');
SELECT t.gagal($$UPDATE arsip_manifest SET status = 'terverifikasi' WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000e1'$$, '23000', 'B2: online_dihapus cannot become terverifikasi');
SELECT t.gagal($$UPDATE arsip_manifest SET sha256 = repeat('b', 64) WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000e1'$$, '23000', 'B2: the digest of a finished unit does not change');
SELECT t.gagal($$UPDATE arsip_manifest SET objek_kunci = 'arsip/transaction_log/lain.parquet' WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000e1'$$, '23000', 'B2: the object key of a finished unit does not change');
SELECT t.gagal($$UPDATE arsip_manifest SET jumlah_baris = 9, dek_terbungkus = '\x00' WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000e1'$$, '23000', 'B2: the row count and the wrapped DEK of a finished unit do not change');
SELECT t.jalan($$UPDATE arsip_manifest SET status = 'objek_dihapus', objek_dihapus_at = now() WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000e1'$$, 'B2: the bucket lifecycle may move a finished unit to objek_dihapus');
SELECT t.gagal($$UPDATE arsip_manifest SET status = 'online_dihapus' WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000e1'$$, '23000', 'B2: objek_dihapus is final');
ROLLBACK TO SAVEPOINT s7e;

ROLLBACK;
