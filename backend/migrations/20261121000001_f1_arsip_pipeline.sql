-- F1 archive pipeline (BE-4): what the job, the restore worker and the auditor search need from the database.
-- Source: ADR-0006 section 8 (D6), ADR-0001 section 7, docs/db/skema-f1.md section 3 items 6 and 7.
-- Additive except the deliberate changes named below. Rollback: backend/db/rollback/20261121000001_f1_arsip_pipeline.down.sql.
-- The indexes the pipeline needs are separate `-- no-transaction` files (CREATE INDEX CONCURRENTLY cannot run in a
-- transaction block): 20261121000002 .. 20261121000004. The delete function exists from this file on, but nothing calls it
-- until the worker is configured, which happens after the migrate job has applied all of them.
--
--   1. retensi_online_hari (konfigurasi_platform): how long transaction_log rows stay online. 90 days is an
--      ASSUMPTION (Q-02 is still open, ADR-0006 F1-T3); the number is a setting so the owner's answer needs no deploy.
--      fn_arsip_batas_tanggal() is the one place that turns it into a WIB date; the controller, the job and the admin
--      API all read it through that function.
--   2. AR-04, the online delete. tg_append_only now lets a DELETE on public.transaction_log through while the
--      transaction-local variable poolrouter.arsip_hapus is 'ya', and only fn_arsip_hapus_online sets it. Any session
--      can set a custom variable, so the variable is not the permission: the DELETE privilege is. Only the function
--      owner has it (pr_job_arsip, pr_worker and the rest have none, db test 57), and the function checks everything
--      the delete depends on before it sets the variable: the manifest is terverifikasi, the date is past retention
--      (recomputed here, not taken from the caller), and the rows marked archived equal the manifest row count.
--      The old branch `current_user = 'pr_job_arsip'` is gone: that role never had a DELETE grant, so it was dead.
--   3. request_final_log_fk is replaced by a write-time check. It made every delete of a final attempt impossible
--      (a done or failed request must name its final log, T-05 freezes that pointer, and a NO ACTION FK on the log
--      table refuses to delete the row it names). The check keeps the guarantee that matters, a request never gets
--      a final_kode_transaksi that does not exist at write time; what changes is that the pointer may name a row that
--      has since moved to the archive. data_balikan_item.kode_transaksi keeps its FK: a log row a data balikan item
--      still needs is exactly what H-02 holds back, so fn_arsip_hapus_online skips those rows and counts them in
--      jumlah_dikecualikan_h02. "Still needed" is exactly fn_ditahan_data_balikan (a done provider request of a provider
--      with data balikan whose request is not in a `diterima` batch, whether or not it has an item yet), so the delete and
--      the H-01/H-02 rule cannot drift apart.
--   4. audit_akses: cari_nik may carry sumber = 'arsip' (with the restore id), which chk_audit_target_restore used to
--      forbid while chk_audit_sumber_arsip demanded it. fn_auditor_cari_nik and fn_ekspor_log_auditor take the version
--      of the HMAC key and store it in kunci_hmac_versi (the column exists since F1): a new row is keyed, a row with
--      NULL there is a legacy unkeyed SHA-256 from before BE-4. Nothing reads audit_akses by nik_hmac, so there is no
--      search that would have to look at both. The `nik_hmac` key is no longer copied into filter_kueri for new rows (the
--      column holds it); the key version has no default any more, because NULL marks a legacy unkeyed digest.
--   5. A manifest that reached online_dihapus is frozen (tg_arsip_manifest_beku): the object it describes is the only
--      copy of rows that no longer exist online, so a stale writer cannot reset it.
--   6. retensi_online_hari changes only through fn_arsip_ubah_retensi (who and why in audit_konfigurasi).
--   7. pr_worker may update the result columns of transaction_log only (not archived_at); pr_job_arsip no longer reads
--      audit_akses; a per-auditor cap on active restores; a fingerprint per NIK HMAC key version; the controller can
--      expire restores on its own schedule.

-- A migration that cannot get a lock within 3 s fails (and is rerun) instead of queueing behind long transactions and
-- blocking everything behind it. LOCAL: it ends with this transaction, so it does not leak into later migrations on
-- the same connection.
SET LOCAL lock_timeout = '3s';

-- ---------------------------------------------------------------- retention (Q-02, assumption)
CREATE FUNCTION tg_konfigurasi_retensi() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF NEW.kunci <> 'retensi_online_hari' THEN
    RETURN NEW;
  END IF;
  -- 30 days: a window shorter than a month would archive what an operator still searches daily. 3650: ten years.
  IF jsonb_typeof(NEW.nilai) <> 'number' OR (NEW.nilai #>> '{}') !~ '^[0-9]{2,4}$'
     OR (NEW.nilai #>> '{}')::integer NOT BETWEEN 30 AND 3650 THEN
    RAISE EXCEPTION 'retensi_online_hari harus bilangan bulat 30 - 3650' USING ERRCODE = 'check_violation';
  END IF;
  -- A shorter window deletes online rows on the next cycle, so a change has to say who and why: only
  -- fn_arsip_ubah_retensi (which writes audit_konfigurasi) opens this door. The seed INSERT of this migration passes.
  IF TG_OP = 'UPDATE' AND NEW.nilai IS DISTINCT FROM OLD.nilai
     AND coalesce(current_setting('poolrouter.retensi_lewat_fungsi', true), '') <> 'ya' THEN
    RAISE EXCEPTION 'retensi_online_hari berubah hanya lewat fn_arsip_ubah_retensi (pelaku dan alasan tercatat)'
      USING ERRCODE = 'insufficient_privilege';
  END IF;
  RETURN NEW;
END $$;
CREATE TRIGGER konfigurasi_platform_retensi BEFORE INSERT OR UPDATE ON konfigurasi_platform
  FOR EACH ROW EXECUTE FUNCTION tg_konfigurasi_retensi();
INSERT INTO konfigurasi_platform (kunci, nilai) VALUES ('retensi_online_hari', '90'::jsonb)   -- [asumsi, Q-02]
  ON CONFLICT (kunci) DO NOTHING;

-- The one way to change the window: a platform admin and a reason (10..500 characters), recorded in audit_konfigurasi with
-- the old and the new value. Returns the old value. A shorter window makes the job archive what just fell due on its
-- next cycle; a longer one brings nothing back.
CREATE FUNCTION fn_arsip_ubah_retensi(p_pengguna_id uuid, p_hari integer, p_alasan text) RETURNS integer
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
  v_lama jsonb;
BEGIN
  IF NOT fn_punya_peran(p_pengguna_id, 'platform_admin') THEN
    RAISE EXCEPTION 'hanya platform_admin aktif yang mengubah retensi_online_hari' USING ERRCODE = 'insufficient_privilege';
  END IF;
  IF p_alasan IS NULL OR length(btrim(p_alasan)) NOT BETWEEN 10 AND 500 THEN
    RAISE EXCEPTION 'alasan wajib, 10 sampai 500 karakter' USING ERRCODE = 'check_violation';
  END IF;
  SELECT nilai INTO v_lama FROM konfigurasi_platform WHERE kunci = 'retensi_online_hari' FOR UPDATE;
  IF NOT FOUND THEN
    RAISE EXCEPTION 'baris retensi_online_hari tidak ada' USING ERRCODE = 'no_data_found';
  END IF;
  PERFORM set_config('poolrouter.retensi_lewat_fungsi', 'ya', true);
  UPDATE konfigurasi_platform SET nilai = to_jsonb(p_hari), diubah_at = now(), diubah_oleh = p_pengguna_id
   WHERE kunci = 'retensi_online_hari';
  PERFORM set_config('poolrouter.retensi_lewat_fungsi', '', true);
  INSERT INTO audit_konfigurasi (audit_konfigurasi_id, pengguna_id, entitas_jenis, entitas_id, aksi, nilai_lama, nilai_baru, alasan)
  VALUES (uuidv7(), p_pengguna_id, 'konfigurasi_platform', NULL, 'ubah',
          jsonb_build_object('kunci', 'retensi_online_hari', 'nilai', v_lama),
          jsonb_build_object('kunci', 'retensi_online_hari', 'nilai', p_hari), btrim(p_alasan));
  RETURN (v_lama #>> '{}')::integer;
END $$;
REVOKE ALL ON FUNCTION fn_arsip_ubah_retensi(uuid, integer, text) FROM PUBLIC;

-- The first WIB date that is still online: a unit (provider, date) is due for the archive when date < this value.
-- SECURITY DEFINER so the controller and the job role need no grant on konfigurasi_platform for it.
CREATE FUNCTION fn_arsip_batas_tanggal() RETURNS date
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
  SELECT (now() AT TIME ZONE 'Asia/Jakarta')::date - coalesce((SELECT (nilai #>> '{}')::integer FROM konfigurasi_platform WHERE kunci = 'retensi_online_hari'), 90);
$$;
REVOKE ALL ON FUNCTION fn_arsip_batas_tanggal() FROM PUBLIC;

-- The controller decides which providers have a unit to archive. It reads four non-personal columns of the manifest
-- (a manifest that is not finished means a unit a crash left half way) and, from transaction_log, only the columns it
-- already reads (provider_id, requested_at, status_akses, archived_at). Never dek_terbungkus, never the object key.

-- The restore worker reads the validity of a restore (restore_masa_berlaku_hari, default 14) through the same
-- function the other roles use.

-- ---------------------------------------------------------------- audit_akses (restore and keyed HMAC)
-- A cari_nik row is online (no restore id) or archive (restore id); minta_restore and restore_arsip always carry one.
-- The new CHECK is weaker than the one it replaces, so every existing row satisfies it. It is added validated: that scans
-- audit_akses once under the table lock, which is acceptable for the admin audit trail (not on the request path) and is
-- bounded by lock_timeout above. NOT VALID followed by VALIDATE inside this one transaction would hold the same lock for
-- the whole transaction and gain nothing.
ALTER TABLE audit_akses DROP CONSTRAINT chk_audit_target_restore;
ALTER TABLE audit_akses ADD CONSTRAINT chk_audit_target_restore CHECK (
  CASE WHEN aksi IN ('minta_restore', 'restore_arsip') THEN target_restore_id IS NOT NULL
       WHEN aksi = 'cari_nik' THEN (target_restore_id IS NOT NULL) = (sumber = 'arsip')
       ELSE target_restore_id IS NULL END);

-- ---------------------------------------------------------------- AR-04: the online delete
CREATE OR REPLACE FUNCTION tg_append_only() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF TG_OP = 'DELETE' AND TG_TABLE_SCHEMA = 'public' AND TG_TABLE_NAME = 'transaction_log'
     AND coalesce(current_setting('poolrouter.arsip_hapus', true), '') = 'ya' THEN
    RETURN OLD;
  END IF;
  RAISE EXCEPTION '% bersifat append-only', TG_TABLE_NAME USING ERRCODE = 'integrity_constraint_violation';
END $$;

-- request.final_kode_transaksi: from an FK that blocks the archive to a check at write time (see the header).
ALTER TABLE request DROP CONSTRAINT request_final_log_fk;
CREATE FUNCTION tg_request_final_log_ada() RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
BEGIN
  IF NEW.final_kode_transaksi IS NULL OR (TG_OP = 'UPDATE' AND NEW.final_kode_transaksi IS NOT DISTINCT FROM OLD.final_kode_transaksi) THEN
    RETURN NULL;
  END IF;
  IF NOT EXISTS (SELECT 1 FROM transaction_log l WHERE l.kode_transaksi = NEW.final_kode_transaksi) THEN
    RAISE EXCEPTION 'request % menunjuk final_kode_transaksi % yang tidak ada di transaction_log', NEW.request_id, NEW.final_kode_transaksi
      USING ERRCODE = 'foreign_key_violation';
  END IF;
  RETURN NULL;
END $$;
CREATE CONSTRAINT TRIGGER request_final_log_ada AFTER INSERT OR UPDATE OF final_kode_transaksi ON request
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION tg_request_final_log_ada();

-- Deletes the rows of one verified unit (provider, WIB date) from transaction_log. Returns how many went.
-- Every precondition is checked here, in the transaction that deletes, so a bug or a replay in the job cannot remove a
-- row whose copy was not verified:
--   * the manifest is terverifikasi (a second call on online_dihapus returns 0);
--   * the unit's date is past the retention window, recomputed now;
--   * the rows of the unit marked archived (archived_at, set by the job after the check of the object) are exactly
--     jumlah_baris: a row that arrived late or a row the object never held makes the numbers disagree and nothing is deleted.
-- Rows still needed by data balikan stay online (H-02), and they are archived too: the object holds every completed row of
-- the unit, held or not, so the count above stays one number. A row is held when fn_ditahan_data_balikan says so (a done
-- provider request of a provider with data balikan, with no `diterima` batch yet, with or without an item) or when a
-- data_balikan_item still references it (that FK stays, and no job removes items). The DELETE also stays inside the
-- kode_transaksi range the manifest recorded. jumlah_dikecualikan_h02 is what the DELETE left behind
-- (jumlah_baris - deleted), so the two numbers cannot disagree. Held rows are never released later: a unit that is
-- online_dihapus is not visited again (docs/db/skema-f1.md section 7).
CREATE FUNCTION fn_arsip_hapus_online(p_manifest_id uuid) RETURNS bigint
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
REVOKE ALL ON FUNCTION fn_arsip_hapus_online(uuid) FROM PUBLIC;

-- Once a unit is online_dihapus its object is the only copy of rows that no longer exist online. The job guards its
-- own updates with the status it expects, but a worker that lost its advisory lock (a dropped connection, a long pause)
-- may still run, so the database refuses what such a worker could do: nothing in a manifest that reached
-- online_dihapus changes, except legal_hold and the move to objek_dihapus (the bucket lifecycle at the end of the
-- retention). objek_dihapus is final.
CREATE FUNCTION tg_arsip_manifest_beku() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF OLD.status = 'objek_dihapus' THEN
    RAISE EXCEPTION 'manifest % sudah objek_dihapus dan tidak berubah lagi', OLD.manifest_id USING ERRCODE = 'integrity_constraint_violation';
  END IF;
  IF OLD.status = 'online_dihapus' THEN
    IF NEW.status NOT IN ('online_dihapus', 'objek_dihapus')
       OR (to_jsonb(NEW) - 'status' - 'objek_dihapus_at' - 'legal_hold') IS DISTINCT FROM (to_jsonb(OLD) - 'status' - 'objek_dihapus_at' - 'legal_hold') THEN
      RAISE EXCEPTION 'manifest % sudah online_dihapus: hanya objek_dihapus yang boleh menyusul', OLD.manifest_id USING ERRCODE = 'integrity_constraint_violation';
    END IF;
  END IF;
  RETURN NEW;
END $$;
CREATE TRIGGER arsip_manifest_beku BEFORE UPDATE ON arsip_manifest
  FOR EACH ROW EXECUTE FUNCTION tg_arsip_manifest_beku();

-- ---------------------------------------------------------------- auditor search: online plus restored, keyed HMAC
-- The old functions are dropped (not overloaded): the old signature would stay callable with an unkeyed digest.
DROP FUNCTION fn_auditor_cari_nik(uuid, text, text, timestamptz, timestamptz, text, text, text);
DROP FUNCTION fn_ekspor_log_auditor(uuid, uuid, text, text, text, timestamptz, timestamptz, uuid, text, text, text);

-- US-14 and ADR-0006 section 8 item 3: one search over the online table and over the caller's own ready restores.
-- One cari_nik row per call for the online side (also when nothing is found, as before) and one more row per restore
-- consulted (sumber = 'arsip', target_restore_id), because a single audit row can name one restore only.
-- A restore is consulted when it belongs to the caller, is siap and unexpired, overlaps the range, and either holds
-- everything (no NIK filter) or holds this NIK (its filter has this HMAC for the current key version).
-- Only rows of the restores consulted above are returned, so every archive row that leaves this function has an audit row
-- naming the restore it came from. A row that is online and restored (H-02 kept it online) is returned once, as online.
CREATE FUNCTION fn_auditor_cari_nik(p_pengguna_id uuid, p_nik text, p_nik_hmac text, p_dari timestamptz, p_sampai timestamptz,
                                    p_alasan text, p_ip text, p_sesi text, p_kunci_hmac_versi integer)
RETURNS TABLE (kode_transaksi uuid, request_id uuid, client_id uuid, requested_at timestamptz, status_akses text, sumber text, provider_id uuid)
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
  v_n integer;
  v_restore record;
  v_konsultasi uuid[] := ARRAY[]::uuid[];
  v_tersamar text := repeat('*', 12) || right(p_nik, 4);
  v_filter jsonb;
BEGIN
  -- No default and no NULL: a row with a NULL version reads as a legacy unkeyed digest, so a caller that forgot the
  -- version would write a keyed digest that looks unkeyed.
  IF p_kunci_hmac_versi IS NULL THEN
    RAISE EXCEPTION 'p_kunci_hmac_versi wajib diisi' USING ERRCODE = 'null_value_not_allowed';
  END IF;
  IF NOT fn_punya_peran(p_pengguna_id, 'auditor') THEN
    PERFORM fn_catat_ditolak(p_pengguna_id, 'tidak_berwenang', jsonb_build_object('rentang', jsonb_build_array(p_dari, p_sampai)), p_ip, p_sesi);
    RETURN;
  END IF;
  IF p_alasan IS NULL OR length(btrim(p_alasan)) = 0 THEN
    RAISE EXCEPTION 'alasan wajib' USING ERRCODE = 'check_violation';
  END IF;
  -- the pseudonym is in the nik_hmac column; copying it into filter_kueri duplicated it
  v_filter := jsonb_build_object('nik_tersamar', v_tersamar, 'dari', p_dari, 'sampai', p_sampai);
  SELECT count(*) INTO v_n FROM transaction_log l
   WHERE l.nik = p_nik AND l.requested_at >= p_dari AND l.requested_at < p_sampai;
  INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, filter_kueri, nik_hmac, nik_tersamar, jumlah_record, alasan, hasil,
                           sumber_ip, sesi_id, kunci_hmac_versi)
  VALUES (uuidv7(), p_pengguna_id, 'auditor', 'cari_nik', 'utuh', v_filter, p_nik_hmac, v_tersamar, v_n, p_alasan, 'diizinkan',
          p_ip, p_sesi, p_kunci_hmac_versi);
  FOR v_restore IN
    SELECT p.restore_id FROM arsip_restore_permintaan p
     WHERE p.diminta_oleh = p_pengguna_id AND p.status = 'siap' AND p.kedaluwarsa_at > now()
       AND p.rentang_mulai::timestamp AT TIME ZONE 'Asia/Jakarta' < p_sampai
       AND (p.rentang_selesai + 1)::timestamp AT TIME ZONE 'Asia/Jakarta' > p_dari
       AND (p.nik_hmac_per_versi IS NULL
            OR p.nik_hmac_per_versi @> jsonb_build_array(jsonb_build_object('versi', p_kunci_hmac_versi, 'hmac', p_nik_hmac)))
     ORDER BY p.restore_id
  LOOP
    SELECT count(DISTINCT a.kode_transaksi) INTO v_n FROM arsip_pulih.transaction_log a
     WHERE a.restore_id = v_restore.restore_id AND a.nik = p_nik AND a.requested_at >= p_dari AND a.requested_at < p_sampai
       AND NOT EXISTS (SELECT 1 FROM transaction_log o WHERE o.kode_transaksi = a.kode_transaksi);
    INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, filter_kueri, nik_hmac, nik_tersamar, jumlah_record, alasan, hasil,
                             sumber_ip, sesi_id, kunci_hmac_versi, sumber, target_restore_id)
    VALUES (uuidv7(), p_pengguna_id, 'auditor', 'cari_nik', 'utuh', v_filter, p_nik_hmac, v_tersamar, v_n, p_alasan, 'diizinkan',
            p_ip, p_sesi, p_kunci_hmac_versi, 'arsip', v_restore.restore_id);
    v_konsultasi := v_konsultasi || v_restore.restore_id;
  END LOOP;
  RETURN QUERY
    SELECT l.kode_transaksi, l.request_id, l.client_id, l.requested_at, l.status_akses, 'online'::text, l.provider_id
      FROM transaction_log l
     WHERE l.nik = p_nik AND l.requested_at >= p_dari AND l.requested_at < p_sampai
    UNION ALL
    SELECT d.kode_transaksi, d.request_id, d.client_id, d.requested_at, d.status_akses, 'arsip'::text, d.provider_id
      FROM (SELECT DISTINCT ON (a.kode_transaksi) a.kode_transaksi, a.request_id, a.client_id, a.requested_at, a.status_akses, a.provider_id
              FROM arsip_pulih.transaction_log a
              JOIN arsip_restore_permintaan p ON p.restore_id = a.restore_id
             WHERE a.restore_id = ANY (v_konsultasi)
               AND a.nik = p_nik AND a.requested_at >= p_dari AND a.requested_at < p_sampai
               AND NOT EXISTS (SELECT 1 FROM transaction_log o WHERE o.kode_transaksi = a.kode_transaksi)
             ORDER BY a.kode_transaksi) d
    ORDER BY 4, 1;
END $$;

-- E-01..E-05, unchanged except for the key version stored in the audit row (required now) and the missing nik_hmac copy in filter_kueri.
CREATE FUNCTION fn_ekspor_log_auditor(p_pengguna_id uuid, p_audit_id uuid, p_alasan text, p_nik_hmac text, p_nik_tersamar text,
                                      p_dari timestamptz, p_sampai timestamptz, p_client_id uuid, p_ip text, p_sesi text,
                                      p_nik text, p_kunci_hmac_versi integer)
RETURNS TABLE (audit_id uuid, berkas bytea, ekspor_checksum text, jumlah_record integer, hasil text)
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
  v_batas integer;
  v_n integer;
  v_csv text;
  v_bytes bytea;
  v_sum text;
  v_filter jsonb;
BEGIN
  IF p_kunci_hmac_versi IS NULL THEN
    RAISE EXCEPTION 'p_kunci_hmac_versi wajib diisi' USING ERRCODE = 'null_value_not_allowed';
  END IF;
  v_filter := jsonb_strip_nulls(jsonb_build_object('nik_tersamar', p_nik_tersamar,
                                                    'dari', p_dari, 'sampai', p_sampai, 'client_id', p_client_id));
  IF NOT fn_punya_peran(p_pengguna_id, 'auditor') THEN
    PERFORM fn_catat_ditolak(p_pengguna_id, 'tidak_berwenang', v_filter, p_ip, p_sesi);
    RETURN QUERY SELECT p_audit_id, NULL::bytea, NULL::text, 0, 'ditolak'::text;
    RETURN;
  END IF;
  IF p_alasan IS NULL OR length(btrim(p_alasan)) = 0 THEN
    RAISE EXCEPTION 'alasan wajib' USING ERRCODE = 'check_violation';
  END IF;
  SELECT (nilai #>> '{}')::integer INTO v_batas FROM konfigurasi_platform WHERE kunci = 'ekspor_batas_baris';
  SELECT count(*) INTO v_n FROM transaction_log l
   WHERE l.requested_at >= p_dari AND l.requested_at < p_sampai
     AND (p_client_id IS NULL OR l.client_id = p_client_id) AND (p_nik IS NULL OR l.nik = p_nik) AND l.nik IS NOT NULL;
  IF v_n > v_batas THEN
    INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, filter_kueri, nik_hmac, nik_tersamar, jumlah_record, alasan, hasil,
                             sumber_ip, sesi_id, kunci_hmac_versi)
    VALUES (p_audit_id, p_pengguna_id, 'auditor', 'ekspor', 'utuh', v_filter, p_nik_hmac, p_nik_tersamar, v_n, p_alasan, 'ditolak',
            p_ip, p_sesi, p_kunci_hmac_versi);
    RETURN QUERY SELECT p_audit_id, NULL::bytea, NULL::text, v_n, 'ditolak'::text;
    RETURN;
  END IF;
  -- E-04: fixed header, nik as text, +07:00 offsets, ordered by requested_at then kode_transaksi, spreadsheet-injection prefix (E-02).
  SELECT 'nik,requested_at,status_akses,kode_transaksi,queue_id,client_id' || E'\n' || coalesce(string_agg(
           format('%s,%s,%s,%s,%s,%s',
             CASE WHEN l.nik ~ '^[=+\-@\t\r]' THEN '''' || l.nik ELSE l.nik END,
             to_char(l.requested_at AT TIME ZONE 'Asia/Jakarta', 'YYYY-MM-DD"T"HH24:MI:SS.US') || '+07:00',
             coalesce(l.status_akses, ''), l.kode_transaksi, l.request_id, l.client_id),
           E'\n' ORDER BY l.requested_at, l.kode_transaksi), '') || CASE WHEN v_n > 0 THEN E'\n' ELSE '' END
    INTO v_csv
    FROM transaction_log l
   WHERE l.requested_at >= p_dari AND l.requested_at < p_sampai
     AND (p_client_id IS NULL OR l.client_id = p_client_id) AND (p_nik IS NULL OR l.nik = p_nik) AND l.nik IS NOT NULL;
  v_bytes := convert_to(v_csv, 'UTF8');
  v_sum := encode(sha256(v_bytes), 'hex');
  INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, filter_kueri, nik_hmac, nik_tersamar, jumlah_record,
                           ekspor_checksum, alasan, hasil, sumber_ip, sesi_id, kunci_hmac_versi)
   VALUES (p_audit_id, p_pengguna_id, 'auditor', 'ekspor', 'utuh', v_filter, p_nik_hmac, p_nik_tersamar, v_n,
          v_sum, p_alasan, 'diizinkan', p_ip, p_sesi, p_kunci_hmac_versi);
  RETURN QUERY SELECT p_audit_id, v_bytes, v_sum, v_n, 'diizinkan'::text;
END $$;

REVOKE ALL ON FUNCTION fn_auditor_cari_nik(uuid, text, text, timestamptz, timestamptz, text, text, text, integer) FROM PUBLIC;
REVOKE ALL ON FUNCTION fn_ekspor_log_auditor(uuid, uuid, text, text, text, timestamptz, timestamptz, uuid, text, text, text, integer) FROM PUBLIC;

-- ---------------------------------------------------------------- narrower grants
-- pr_worker completes a log row (the result columns the handler writes); it never touches archived_at, which belongs to
-- pr_job_arsip alone. (Before, UPDATE was table-wide, and R-03 only froze the other columns of a complete row.)
-- The job archives transaction_log only; it has no business in the audit trail (F1-6.5 granted it for a later archive of
-- audit_akses itself, which BE-4 does not build).

-- ---------------------------------------------------------------- one key, one fingerprint per version
-- A process started with the wrong POOLROUTER_NIK_HMAC_KEY would hash NIKs into pseudonyms nothing else can match: audit rows
-- and archive objects written by it could never be found again. Every process that holds the key registers a fingerprint of
-- each version (HMAC-SHA256 of a fixed label under that version's key, hex) the first time it starts and compares it
-- afterwards; a mismatch is a refusal to start. The fingerprint is a MAC of a constant, not of any NIK, so it reveals nothing
-- the pseudonyms do not.
CREATE TABLE nik_hmac_kunci_sidik (
  versi integer PRIMARY KEY CHECK (versi >= 1),
  sidik char(64) NOT NULL CHECK (sidik ~ '^[0-9a-f]{64}$'),
  dicatat_at timestamptz NOT NULL DEFAULT now()
);
CREATE TRIGGER nik_hmac_kunci_sidik_immutable BEFORE UPDATE OR DELETE ON nik_hmac_kunci_sidik
  FOR EACH ROW EXECUTE FUNCTION tg_immutable();
REVOKE ALL ON nik_hmac_kunci_sidik FROM PUBLIC;
-- Registers the fingerprint of a version when none exists, then says whether the stored one equals the given one.
CREATE FUNCTION fn_nik_hmac_sidik_cocok(p_versi integer, p_sidik text) RETURNS boolean
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
BEGIN
  INSERT INTO nik_hmac_kunci_sidik (versi, sidik) VALUES (p_versi, p_sidik) ON CONFLICT (versi) DO NOTHING;
  RETURN EXISTS (SELECT 1 FROM nik_hmac_kunci_sidik WHERE versi = p_versi AND sidik = p_sidik);
END $$;
REVOKE ALL ON FUNCTION fn_nik_hmac_sidik_cocok(integer, text) FROM PUBLIC;

-- ---------------------------------------------------------------- restores: a cap per auditor, expiry by the controller
-- An auditor may have at most restore_aktif_maks_per_auditor (default 5) requests that are antre, berjalan or siap: every one
-- of them copies archive rows (Rahasia) into arsip_pulih for 14 days. The count and the insert are serialised per auditor
-- with a transaction advisory lock, so two requests at the cap minus one cannot both pass. SQLSTATE 54000 is the one the
-- API maps to 409 batas_restore_aktif.
CREATE FUNCTION tg_restore_batas_aktif() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
  v_maks integer := fn_konfigurasi_int('restore_aktif_maks_per_auditor', 5);
  v_n integer;
BEGIN
  IF NEW.status NOT IN ('antre', 'berjalan', 'siap') THEN
    RETURN NEW;
  END IF;
  PERFORM pg_advisory_xact_lock(hashtextextended('arsip_restore_aktif:' || NEW.diminta_oleh::text, 0));
  SELECT count(*) INTO v_n FROM arsip_restore_permintaan p
   WHERE p.diminta_oleh = NEW.diminta_oleh AND p.status IN ('antre', 'berjalan', 'siap');
  IF v_n >= v_maks THEN
    RAISE EXCEPTION 'auditor % sudah punya % restore aktif (batas %)', NEW.diminta_oleh, v_n, v_maks USING ERRCODE = 'program_limit_exceeded';
  END IF;
  RETURN NEW;
END $$;
CREATE TRIGGER arsip_restore_batas_aktif BEFORE INSERT ON arsip_restore_permintaan
  FOR EACH ROW EXECUTE FUNCTION tg_restore_batas_aktif();

-- What the expiry loop of the restore worker selects, for the controller too: a ready request past its expiry, and a failed
-- one past 14 days. The controller expires restores on its own schedule, so rows of an archive lane that was switched off
-- do not stay in arsip_pulih past their 14 days. The controller reads no request table; it gets only these ids.
CREATE FUNCTION fn_arsip_pulih_jatuh_tempo(p_maks integer) RETURNS SETOF uuid
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
  SELECT restore_id FROM arsip_restore_permintaan
   WHERE (status = 'siap' AND kedaluwarsa_at <= now()) OR (status = 'gagal' AND diminta_at < now() - make_interval(days => 14))
   ORDER BY diminta_at LIMIT greatest(p_maks, 0);
$$;
REVOKE ALL ON FUNCTION fn_arsip_pulih_jatuh_tempo(integer) FROM PUBLIC;
