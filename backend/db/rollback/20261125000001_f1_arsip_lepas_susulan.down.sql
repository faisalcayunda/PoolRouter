-- Rollback of 20261125000001_f1_arsip_lepas_susulan.sql. Run as poolrouter_owner, before the rollback of 20261124000001.
-- Two functions, no data: nothing to refuse. Puts them back as 20261124000001 defined them: the first pass without the
-- fn_arsip_menunggu_purge test, the item check without the row lock.

SET LOCAL lock_timeout = '3s';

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
     AND NOT fn_arsip_baris_ditahan(l.request_id, l.kode_transaksi);
  GET DIAGNOSTICS v_hapus = ROW_COUNT;
  PERFORM set_config('poolrouter.arsip_hapus', '', true);
  UPDATE arsip_manifest SET status = 'online_dihapus', online_dihapus_at = now(), jumlah_dikecualikan_h02 = (m.jumlah_baris - v_hapus)::integer
   WHERE manifest_id = p_manifest_id;
  RETURN v_hapus;
END $$;

CREATE OR REPLACE FUNCTION tg_balikan_item_log_ada() RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
BEGIN
  IF TG_OP = 'UPDATE' AND NEW.kode_transaksi IS NOT DISTINCT FROM OLD.kode_transaksi THEN
    RETURN NULL;
  END IF;
  IF NOT EXISTS (SELECT 1 FROM transaction_log l WHERE l.kode_transaksi = NEW.kode_transaksi) THEN
    RAISE EXCEPTION 'item data balikan (batch %, request %) menunjuk kode_transaksi % yang tidak ada di transaction_log', NEW.batch_id, NEW.request_id, NEW.kode_transaksi
      USING ERRCODE = 'foreign_key_violation';
  END IF;
  RETURN NULL;
END $$;
