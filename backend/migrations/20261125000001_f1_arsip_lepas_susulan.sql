-- F1 archive, follow-up to 20261124000001 (database review of the held-row release).
-- Rollback: backend/db/rollback/20261125000001_f1_arsip_lepas_susulan.down.sql (puts both functions back as 20261124000001 had them).
--
--   1. fn_arsip_hapus_online (first pass) skips a row whose request P-03 (fn_purge_p03) has not purged yet, the same
--      fn_arsip_menunggu_purge test the release pass uses. Since 20261124000001 an item in an accepted batch no longer holds a row,
--      so a row whose request was accepted in a batch but not purged yet was deleted at the first pass; P-03 selects requests joined
--      to their final log row, so that request then dropped out of it and kept its payloads (NIK) for ever. The skipped row stays
--      online, counts in jumlah_dikecualikan_h02 (jumlah_baris minus what was deleted, so the cap of the release pass still balances)
--      and the release pass takes it once the purge has run. Applies to every provider, not only those with data balikan: the
--      purge has to come before the delete for any done or failed request with a metadata_only log row.
--   2. tg_balikan_item_log_ada takes FOR KEY SHARE on the log row it points at, as the FK it replaced did: a release delete
--      (it needs FOR UPDATE on the row) now waits for the transaction that writes the item instead of racing it.
-- Both are CREATE OR REPLACE of a function: no table lock, privileges and the trigger stay as they are.

SET LOCAL lock_timeout = '3s';

-- ---------------------------------------------------------------- 2. the item check locks the row
CREATE OR REPLACE FUNCTION tg_balikan_item_log_ada() RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
BEGIN
  IF TG_OP = 'UPDATE' AND NEW.kode_transaksi IS NOT DISTINCT FROM OLD.kode_transaksi THEN
    RETURN NULL;
  END IF;
  PERFORM 1 FROM transaction_log l WHERE l.kode_transaksi = NEW.kode_transaksi FOR KEY SHARE;
  IF NOT FOUND THEN
    RAISE EXCEPTION 'item data balikan (batch %, request %) menunjuk kode_transaksi % yang tidak ada di transaction_log', NEW.batch_id, NEW.request_id, NEW.kode_transaksi
      USING ERRCODE = 'foreign_key_violation';
  END IF;
  RETURN NULL;
END $$;

-- ---------------------------------------------------------------- 1. the first pass waits for the purge
-- Same function as in 20261124000001 with one line added to the DELETE: AND NOT fn_arsip_menunggu_purge(...).
CREATE OR REPLACE FUNCTION fn_arsip_hapus_online(p_manifest_id uuid) RETURNS bigint
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
  m arsip_manifest%ROWTYPE;
  v_awal timestamptz;
  v_akhir timestamptz;
  v_arsip bigint;
  v_hapus bigint;
BEGIN
  SELECT * INTO m FROM arsip_manifest WHERE manifest_id = p_manifest_id FOR UPDATE;
  IF NOT FOUND OR m.tabel_sumber <> 'transaction_log' THEN
    RAISE EXCEPTION 'manifest % bukan unit transaction_log yang dikenal', p_manifest_id USING ERRCODE = 'check_violation';
  END IF;
  IF m.status = 'online_dihapus' THEN
    RETURN 0;
  END IF;
  IF m.status <> 'terverifikasi' THEN
    RAISE EXCEPTION 'manifest % berstatus %: hanya objek terverifikasi yang boleh melepas baris online', p_manifest_id, m.status
      USING ERRCODE = 'check_violation';
  END IF;
  IF m.tanggal_wib >= fn_arsip_batas_tanggal() THEN
    RAISE EXCEPTION 'unit % masih di dalam jendela online', m.tanggal_wib USING ERRCODE = 'check_violation';
  END IF;
  v_awal := m.tanggal_wib::timestamp AT TIME ZONE 'Asia/Jakarta';
  v_akhir := (m.tanggal_wib + 1)::timestamp AT TIME ZONE 'Asia/Jakarta';
  SELECT count(*) INTO v_arsip
    FROM transaction_log l
   WHERE l.provider_id = m.provider_id AND l.requested_at >= v_awal AND l.requested_at < v_akhir
     AND l.archived_at IS NOT NULL AND l.status_akses IS NOT NULL;
  IF v_arsip <> m.jumlah_baris THEN
    RAISE EXCEPTION 'unit % (%): % baris berarsip, manifest mencatat %; tidak ada yang dihapus', m.tanggal_wib, p_manifest_id, v_arsip, m.jumlah_baris
      USING ERRCODE = 'check_violation';
  END IF;
  PERFORM set_config('poolrouter.arsip_hapus', 'ya', true);
  DELETE FROM transaction_log l
   WHERE l.provider_id = m.provider_id AND l.requested_at >= v_awal AND l.requested_at < v_akhir
     AND l.archived_at IS NOT NULL AND l.status_akses IS NOT NULL
     AND l.kode_transaksi BETWEEN m.kode_transaksi_min AND m.kode_transaksi_maks
     AND NOT fn_arsip_baris_ditahan(l.request_id, l.kode_transaksi)
     AND NOT fn_arsip_menunggu_purge(l.request_id, l.kode_transaksi);
  GET DIAGNOSTICS v_hapus = ROW_COUNT;
  PERFORM set_config('poolrouter.arsip_hapus', '', true);
  UPDATE arsip_manifest SET status = 'online_dihapus', online_dihapus_at = now(), jumlah_dikecualikan_h02 = (m.jumlah_baris - v_hapus)::integer
   WHERE manifest_id = p_manifest_id;
  RETURN v_hapus;
END $$;
