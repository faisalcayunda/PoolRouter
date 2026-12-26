-- Rollback of 20261124000001_f1_arsip_lepas_ditahan.sql. Run as poolrouter_owner, before the rollback of 20261121000001
-- (this file restores objects that one removes).
-- Refuses while the second pass left anything the old schema cannot hold:
--   * arsip_lepas_catatan has rows: it is the only record of how many held rows were released per unit, and dropping it loses it;
--   * a data_balikan_item names a log row that is gone (a released row): the FK cannot come back validated.
-- SET poolrouter.izinkan_hapus_data_f1_arsip = 'ya' (after the owner's approval) goes ahead: the ledger is dropped and the FK
-- comes back NOT VALID when items dangle (it then refuses new violations and leaves the existing rows alone).
-- The rows already released stay released: their copy is in the archive object; nothing here brings them back online.

SET LOCAL lock_timeout = '3s';

DO $$ BEGIN
  IF coalesce(current_setting('poolrouter.izinkan_hapus_data_f1_arsip', true), '') <> 'ya' THEN
    IF EXISTS (SELECT 1 FROM arsip_lepas_catatan) THEN
      RAISE EXCEPTION 'rollback ditolak: arsip_lepas_catatan berisi pelepasan baris (set poolrouter.izinkan_hapus_data_f1_arsip = ya setelah persetujuan owner)';
    END IF;
    IF EXISTS (SELECT 1 FROM data_balikan_item i WHERE NOT EXISTS (SELECT 1 FROM transaction_log l WHERE l.kode_transaksi = i.kode_transaksi)) THEN
      RAISE EXCEPTION 'rollback ditolak: ada data_balikan_item yang menunjuk baris transaction_log yang sudah dilepas (set poolrouter.izinkan_hapus_data_f1_arsip = ya setelah persetujuan owner)';
    END IF;
  END IF;
END $$;

DROP FUNCTION fn_arsip_lepas_kandidat(uuid);
DROP FUNCTION fn_arsip_lepas_ditahan(uuid);
DROP TABLE arsip_lepas_catatan;

-- the first pass as 20261121000001 defined it (the row guard with the item check in place of fn_arsip_baris_ditahan)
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
     AND NOT fn_ditahan_data_balikan(l.request_id)
     AND NOT EXISTS (SELECT 1 FROM data_balikan_item i WHERE i.kode_transaksi = l.kode_transaksi);
  GET DIAGNOSTICS v_hapus = ROW_COUNT;
  PERFORM set_config('poolrouter.arsip_hapus', '', true);
  UPDATE arsip_manifest SET status = 'online_dihapus', online_dihapus_at = now(), jumlah_dikecualikan_h02 = (m.jumlah_baris - v_hapus)::integer
   WHERE manifest_id = p_manifest_id;
  RETURN v_hapus;
END $$;

DROP FUNCTION fn_arsip_menunggu_purge(uuid, uuid);
DROP FUNCTION fn_arsip_baris_ditahan(uuid, uuid);

-- the FK back (NOT VALID when a released row leaves items dangling)
DROP TRIGGER data_balikan_item_log_ada ON data_balikan_item;
DROP FUNCTION tg_balikan_item_log_ada();
DO $$ BEGIN
  IF EXISTS (SELECT 1 FROM data_balikan_item i WHERE NOT EXISTS (SELECT 1 FROM transaction_log l WHERE l.kode_transaksi = i.kode_transaksi)) THEN
    ALTER TABLE data_balikan_item ADD CONSTRAINT data_balikan_item_kode_transaksi_fkey
      FOREIGN KEY (kode_transaksi) REFERENCES transaction_log (kode_transaksi) NOT VALID;
  ELSE
    ALTER TABLE data_balikan_item ADD CONSTRAINT data_balikan_item_kode_transaksi_fkey
      FOREIGN KEY (kode_transaksi) REFERENCES transaction_log (kode_transaksi);
  END IF;
END $$;
