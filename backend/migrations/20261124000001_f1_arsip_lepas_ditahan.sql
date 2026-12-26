-- F1 archive, second pass (owner decision 2026-11-18): release the rows that the data balikan rule held back at the first pass.
-- Rollback: backend/db/rollback/20261124000001_f1_arsip_lepas_ditahan.down.sql. Builds on 20261121000001 (fn_arsip_hapus_online,
-- tg_append_only, the frozen manifest) and on fn_ditahan_data_balikan (F0).
--
-- Why. fn_arsip_hapus_online skips a row that fn_ditahan_data_balikan holds (a done provider request of a provider with data
-- balikan whose request is not in a `diterima` batch) and a row an item still references. The unit then becomes
-- online_dihapus and is never visited again, so those rows stayed online for ever, even after their batch was accepted. The
-- rows are in the verified object already (archived_at, the manifest range), so keeping them is retention beyond the policy.
--
--   1. data_balikan_item.kode_transaksi: from an FK to a write-time check, the pattern 20261121000001 used for
--      request.final_kode_transaksi. An item (a copy of nik, input and metadata) is written in the same transaction as its
--      request marker and names a log row that exists then; what changes is that the pointer may name a row that has since
--      moved to the archive. The index data_balikan_item_kode_transaksi_idx (20261121000002) stays: the delete functions
--      look items up by kode_transaksi.
--   2. fn_arsip_baris_ditahan(request, kode) is the one place that says "data balikan still needs this row": fn_ditahan_data_balikan
--      or an item in a batch that can still be sent (not `diterima`, not `gagal_permanen`). Item in an accepted batch
--      no longer holds a row, so the first pass releases it too (before, the FK did). fn_arsip_hapus_online is replaced to use it,
--      otherwise unchanged.
--   3. fn_arsip_lepas_ditahan(manifest) is the second pass for one online_dihapus unit: it deletes, through the same guarded path
--      (transaction-local poolrouter.arsip_hapus, the DELETE privilege stays with the function owner, the manifest range,
--      archived_at), the rows that are released now. It refuses a unit that is not online_dihapus (objek_dihapus too: then the online
--      rows are the last copy), a unit inside the online window, and any release that would exceed what the first pass left behind
--      (jumlah_dikecualikan_h02 minus what was released before). A row whose request P-03 (fn_purge_p03) has not purged yet is
--      skipped: that purge joins the log row, so deleting it first would leave the request's payloads for ever.
--      One advisory transaction lock per unit and one transaction: a crash rolls the delete and its ledger row back together, a rerun
--      finds the same rows, and two callers cannot both delete.
--   4. arsip_lepas_catatan is the audit of that: how many rows were released for which unit and when (append-only; the finished
--      manifest is frozen, so the count cannot live there).
--   5. fn_arsip_lepas_kandidat(provider) lists the units that have a releasable row now, with the provider. The controller reads
--      it to publish a provider to the archive queue; the worker runs the pass. The controller never deletes, so switching the
--      archive lane off (empty POOLROUTER_ARSIP_*) still stops every online delete.
-- Locks: DROP CONSTRAINT takes ACCESS EXCLUSIVE on data_balikan_item and on transaction_log for an instant; lock_timeout makes it
-- fail (and be rerun) instead of queueing behind long transactions.

SET LOCAL lock_timeout = '3s';

-- ---------------------------------------------------------------- 1. the FK becomes a write-time check
ALTER TABLE data_balikan_item DROP CONSTRAINT data_balikan_item_kode_transaksi_fkey;
CREATE FUNCTION tg_balikan_item_log_ada() RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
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
CREATE CONSTRAINT TRIGGER data_balikan_item_log_ada AFTER INSERT OR UPDATE OF kode_transaksi ON data_balikan_item
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION tg_balikan_item_log_ada();

-- ---------------------------------------------------------------- 2. what data balikan still needs
CREATE FUNCTION fn_arsip_baris_ditahan(p_request_id uuid, p_kode uuid) RETURNS boolean
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
  SELECT fn_ditahan_data_balikan(p_request_id)
      OR EXISTS (SELECT 1 FROM data_balikan_item i JOIN data_balikan_batch b ON b.batch_id = i.batch_id
                  WHERE i.kode_transaksi = p_kode AND b.status NOT IN ('diterima', 'gagal_permanen'));
$$;
REVOKE ALL ON FUNCTION fn_arsip_baris_ditahan(uuid, uuid) FROM PUBLIC;

-- P-03 (fn_purge_p03) still has to purge the request of this row: it selects requests joined to their final log row, so a
-- request whose row is gone drops out of it and its payloads stay. Only the final attempt (final_kode_transaksi) is joined.
CREATE FUNCTION fn_arsip_menunggu_purge(p_request_id uuid, p_kode uuid) RETURNS boolean
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
  SELECT EXISTS (SELECT 1 FROM request r JOIN transaction_log l ON l.kode_transaksi = r.final_kode_transaksi
                  WHERE r.request_id = p_request_id AND r.final_kode_transaksi = p_kode
                    AND r.status IN ('done', 'failed') AND r.output_purged_at IS NULL AND l.log_mode = 'metadata_only');
$$;
REVOKE ALL ON FUNCTION fn_arsip_menunggu_purge(uuid, uuid) FROM PUBLIC;

-- ---------------------------------------------------------------- 4. the ledger
CREATE TABLE arsip_lepas_catatan (
  catatan_id uuid PRIMARY KEY DEFAULT uuidv7(),
  manifest_id uuid NOT NULL REFERENCES arsip_manifest (manifest_id),
  jumlah integer NOT NULL CHECK (jumlah > 0),
  dilepas_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX arsip_lepas_catatan_manifest_idx ON arsip_lepas_catatan (manifest_id);
CREATE TRIGGER arsip_lepas_catatan_immutable BEFORE UPDATE OR DELETE ON arsip_lepas_catatan
  FOR EACH ROW EXECUTE FUNCTION tg_immutable();
REVOKE ALL ON arsip_lepas_catatan FROM PUBLIC;

-- ---------------------------------------------------------------- 2 (cont.). the first pass uses the same rule
-- Same function as in 20261121000001 with one line changed: the row guard calls fn_arsip_baris_ditahan (the FK it replaced for
-- items is gone). The rollback file puts the old body back.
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

-- ---------------------------------------------------------------- 3. the second pass
CREATE FUNCTION fn_arsip_lepas_ditahan(p_manifest_id uuid) RETURNS bigint
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
  m arsip_manifest%ROWTYPE;
  v_awal timestamptz;
  v_akhir timestamptz;
  v_hapus bigint;
  v_sudah bigint;
BEGIN
  -- Two callers on one unit: the second does nothing (the first deletes, and the next call finds nothing left to do).
  IF NOT pg_try_advisory_xact_lock(hashtextextended('arsip_lepas:' || p_manifest_id::text, 0)) THEN
    RETURN 0;
  END IF;
  SELECT * INTO m FROM arsip_manifest WHERE manifest_id = p_manifest_id FOR UPDATE;
  IF NOT FOUND OR m.tabel_sumber <> 'transaction_log' THEN
    RAISE EXCEPTION 'manifest % bukan unit transaction_log yang dikenal', p_manifest_id USING ERRCODE = 'check_violation';
  END IF;
  -- Only a unit whose first pass is done and whose object still exists: objek_dihapus means the online rows are the last copy.
  IF m.status <> 'online_dihapus' THEN
    RAISE EXCEPTION 'manifest % berstatus %: hanya unit online_dihapus yang melepas baris tahanan', p_manifest_id, m.status
      USING ERRCODE = 'check_violation';
  END IF;
  IF m.tanggal_wib >= fn_arsip_batas_tanggal() THEN
    RAISE EXCEPTION 'unit % masih di dalam jendela online', m.tanggal_wib USING ERRCODE = 'check_violation';
  END IF;
  v_awal := m.tanggal_wib::timestamp AT TIME ZONE 'Asia/Jakarta';
  v_akhir := (m.tanggal_wib + 1)::timestamp AT TIME ZONE 'Asia/Jakarta';
  PERFORM set_config('poolrouter.arsip_hapus', 'ya', true);
  DELETE FROM transaction_log l
   WHERE l.provider_id = m.provider_id AND l.requested_at >= v_awal AND l.requested_at < v_akhir
     AND l.archived_at IS NOT NULL AND l.status_akses IS NOT NULL
     AND l.kode_transaksi BETWEEN m.kode_transaksi_min AND m.kode_transaksi_maks
     AND NOT fn_arsip_baris_ditahan(l.request_id, l.kode_transaksi)
     AND NOT fn_arsip_menunggu_purge(l.request_id, l.kode_transaksi);
  GET DIAGNOSTICS v_hapus = ROW_COUNT;
  PERFORM set_config('poolrouter.arsip_hapus', '', true);
  IF v_hapus > 0 THEN
    SELECT coalesce(sum(c.jumlah), 0) INTO v_sudah FROM arsip_lepas_catatan c WHERE c.manifest_id = p_manifest_id;
    -- The rows to release are the ones the first pass counted in jumlah_dikecualikan_h02. More than that means a row the object
    -- never held got through the guards above: undo the whole delete.
    IF v_sudah + v_hapus > m.jumlah_dikecualikan_h02 THEN
      RAISE EXCEPTION 'unit % (%): % baris dilepas, pelepasan sebelumnya %, tertinggal sejak hapus pertama %; tidak ada yang dihapus', m.tanggal_wib, p_manifest_id, v_hapus, v_sudah, m.jumlah_dikecualikan_h02
        USING ERRCODE = 'check_violation';
    END IF;
    INSERT INTO arsip_lepas_catatan (manifest_id, jumlah) VALUES (p_manifest_id, v_hapus);
  END IF;
  RETURN v_hapus;
END $$;
REVOKE ALL ON FUNCTION fn_arsip_lepas_ditahan(uuid) FROM PUBLIC;

-- ---------------------------------------------------------------- 5. who has something to release
-- Units (and their providers) where the second pass would delete at least one row now. The cheap test first: a unit whose held
-- rows were all released has nothing left to count. Returns ids only (no key, no NIK). p_provider NULL means all providers.
CREATE FUNCTION fn_arsip_lepas_kandidat(p_provider uuid DEFAULT NULL) RETURNS TABLE (manifest_id uuid, provider_id uuid)
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
  SELECT m.manifest_id, m.provider_id
    FROM arsip_manifest m
   WHERE m.tabel_sumber = 'transaction_log' AND m.status = 'online_dihapus' AND m.tanggal_wib < fn_arsip_batas_tanggal()
     AND (p_provider IS NULL OR m.provider_id = p_provider)
     AND m.jumlah_dikecualikan_h02 > coalesce((SELECT sum(c.jumlah) FROM arsip_lepas_catatan c WHERE c.manifest_id = m.manifest_id), 0)
     AND EXISTS (SELECT 1 FROM transaction_log l
                  WHERE l.provider_id = m.provider_id
                    AND l.requested_at >= (m.tanggal_wib::timestamp AT TIME ZONE 'Asia/Jakarta')
                    AND l.requested_at < ((m.tanggal_wib + 1)::timestamp AT TIME ZONE 'Asia/Jakarta')
                    AND l.archived_at IS NOT NULL AND l.status_akses IS NOT NULL
                    AND l.kode_transaksi BETWEEN m.kode_transaksi_min AND m.kode_transaksi_maks
                    AND NOT fn_arsip_baris_ditahan(l.request_id, l.kode_transaksi)
                    AND NOT fn_arsip_menunggu_purge(l.request_id, l.kode_transaksi))
   ORDER BY m.tanggal_wib, m.manifest_id;
$$;
REVOKE ALL ON FUNCTION fn_arsip_lepas_kandidat(uuid) FROM PUBLIC;
